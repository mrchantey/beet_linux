use crate::prelude::*;
use beet::prelude::*;
use rsa::RsaPrivateKey;
use rsa::pkcs1v15::Signature;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::EncodePrivateKey;
use sha2::Sha512;
use std::str::FromStr;
use x509_cert::Certificate;
use x509_cert::builder::Builder;
use x509_cert::builder::RequestBuilder;
use x509_cert::der::EncodePem;
use x509_cert::der::asn1::Ia5String;
use x509_cert::der::pem::LineEnding;
use x509_cert::ext::pkix::SubjectAltName;
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::name::Name;

/// A Samsung account's sign-in, which Samsung's signing service issues a
/// certificate against. [`Debug`] never prints the token.
#[derive(Debug, Clone)]
pub struct SamsungSignIn {
	token: SecretValue,
	user: SmolStr,
}

impl SamsungSignIn {
	/// The page a browser signs in at, as Samsung's own certificate tool
	/// does, ending on the json [`Self::parse`] reads.
	pub const URL: &'static str = "https://account.samsung.com/accounts/TDC/signInGate?clientId=v285zxnl3h&tokenType=TOKEN";

	/// The sign-in the page answered with, its `access_token` and `userId`.
	pub fn parse(json: &str) -> Result<Self> {
		let answer = Value::parse_json(json).map_err(|_| {
			// the parse error would quote the token
			bevyhow!("the sign-in is not the json the page ends on")
		})?;
		let field = |key: &str| {
			answer
				.get(key)
				.and_then(|value| value.as_str().ok())
				.filter(|text| !text.is_empty())
				.ok_or_else(|| bevyhow!("the sign-in holds no `{key}`"))
		};
		Self {
			token: SecretValue::new(field("access_token")?),
			user: field("userId")?.into(),
		}
		.xok()
	}
}

/// A certificate a [`TizenPackage`] is signed with, as Samsung's signing
/// service issues it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TizenCertificate {
	/// Its author's.
	Author,
	/// Its distributor's, public level, for the one TV of this device id.
	Distributor {
		/// The TV's DUID, [`TizenTv::duid`].
		duid: SmolStr,
	},
}

impl TizenCertificate {
	/// The service's endpoint for it.
	pub fn url(&self) -> &'static str {
		match self {
			Self::Author => "https://svdca.samsungqbe.com/apis/v3/authors",
			Self::Distributor { .. } => {
				"https://svdca.samsungqbe.com/apis/v3/distributors"
			}
		}
	}

	/// The certificate that issues it, as PEM.
	fn authority(&self) -> &'static str {
		match self {
			Self::Author => include_str!("../../tizen/kiosk/author-ca.pem"),
			Self::Distributor { .. } => {
				include_str!("../../tizen/kiosk/distributor-ca.pem")
			}
		}
	}

	/// The form's fields beside the sign-in and the request.
	fn fields(&self) -> Vec<(&'static str, &'static str)> {
		let mut fields = vec![("platform", "VD")];
		if let Self::Distributor { .. } = self {
			fields.extend([
				("privilege_level", "Public"),
				("developer_type", "Individual"),
			]);
		}
		fields
	}

	fn subject(&self) -> &'static str {
		match self {
			Self::Author => "CN=beet-kiosk",
			Self::Distributor { .. } => "CN=TizenSDK",
		}
	}

	/// The names the certificate is for beside its subject.
	fn alternative_names(&self) -> Vec<String> {
		match self {
			Self::Author => vec![],
			Self::Distributor { duid } => vec![
				"URN:tizen:packageid=".into(),
				format!("URN:tizen:deviceid={duid}"),
			],
		}
	}

	/// What [`Self::issue`] would send, for a dry run.
	pub fn render(&self) -> String {
		let mut out = format!(
			"POST {}\n  access_token, user_id: the sign-in's\n",
			self.url()
		);
		for (key, value) in self.fields() {
			out.push_str(&format!("  {key}: {value}\n"));
		}
		out.push_str(&format!("  csr: RSA 2048, {}\n", self.subject()));
		for name in self.alternative_names() {
			out.push_str(&format!("    {name}\n"));
		}
		out
	}

	/// Have the service certify a new key, answering the [`TizenSigner`]
	/// bundle: the key, its certificate and the one that issues it. The key
	/// never leaves this machine.
	pub async fn issue(&self, sign_in: &SamsungSignIn) -> Result<SecretValue> {
		let key = RsaPrivateKey::new(&mut SecureRandom::new()?, 2048)?;
		let request = self.request(&key)?;
		let form = self.fields().into_iter().fold(
			Multipart::default()
				.with_part(MultipartPart::field(
					"access_token",
					sign_in.token.expose(),
				))
				.with_part(MultipartPart::field("user_id", &sign_in.user)),
			|form, (key, value)| {
				form.with_part(MultipartPart::field(key, value))
			},
		);
		let (content_type, body) = form
			.with_part(
				MultipartPart::new(MediaBytes::new(
					MediaType::Bytes,
					request.into_bytes(),
				))
				.with_name("csr")
				.with_filename("request.csr"),
			)
			.encode_form();
		let certificate = Request::post(self.url())
			.with_header_raw("content-type", &content_type)
			.with_body(body)
			.send()
			.await?
			.into_result()
			.await?
			.text()
			.await?;
		let bundle = format!(
			"{}{}\n{}",
			key.to_pkcs8_pem(LineEnding::LF)?.as_str(),
			certificate.trim(),
			self.authority()
		);
		TizenSigner::from_pem(&bundle)?;
		SecretValue::new(bundle).xok()
	}

	/// The PKCS#10 request for `key`, as PEM.
	fn request(&self, key: &RsaPrivateKey) -> Result<String> {
		let mut builder = RequestBuilder::new(Name::from_str(self.subject())?)?;
		let names = self
			.alternative_names()
			.into_iter()
			.map(|name| {
				GeneralName::UniformResourceIdentifier(Ia5String::new(&name)?)
					.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		if !names.is_empty() {
			builder.add_extension(&SubjectAltName(names))?;
		}
		builder
			.build::<_, Signature>(&SigningKey::<Sha512>::new(key.clone()))?
			.to_pem(LineEnding::LF)?
			.xok()
	}
}

impl TizenSigner {
	/// When the first of its certificates expires.
	pub fn expires(&self) -> Option<Duration> {
		self.chain()
			.iter()
			.map(|certificate: &Certificate| {
				certificate
					.tbs_certificate()
					.validity()
					.not_after
					.to_unix_duration()
			})
			.min()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use x509_cert::der::DecodePem;

	#[beet::test]
	fn reads_a_sign_in_without_leaking_it() {
		SamsungSignIn::parse(r#"{"access_token":"hush","userId":"user"}"#)
			.unwrap()
			.xmap(|sign_in| format!("{sign_in:?}"))
			.xnot()
			.xpect_contains("hush");
		SamsungSignIn::parse(r#"{"userId":"user"}"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("no `access_token`");
		SamsungSignIn::parse("hush, no json")
			.unwrap_err()
			.to_string()
			.xnot()
			.xpect_contains("hush");
	}

	#[beet::test]
	fn holds_each_authority() {
		for (certificate, name) in [
			(TizenCertificate::Author, "Samsung VD Author CA"),
			(
				TizenCertificate::Distributor {
					duid: "TESTDUID".into(),
				},
				"VD DEVELOPER Public CA",
			),
		] {
			Certificate::from_pem(certificate.authority())
				.unwrap()
				.tbs_certificate()
				.subject()
				.to_string()
				.xpect_contains(name);
		}
	}

	#[beet::test]
	fn requests_a_certificate_for_one_tv() {
		let certificate = TizenCertificate::Distributor {
			duid: "TESTDUID".into(),
		};
		certificate
			.render()
			.xpect_contains("privilege_level: Public")
			.xpect_contains("URN:tizen:deviceid=TESTDUID");
		let key = RsaPrivateKey::new(&mut SecureRandom::new().unwrap(), 2048)
			.unwrap();
		certificate
			.request(&key)
			.unwrap()
			.xpect_starts_with("-----BEGIN CERTIFICATE REQUEST-----");
	}
}
