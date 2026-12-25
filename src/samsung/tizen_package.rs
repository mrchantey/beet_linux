use base64::Engine;
use beet::prelude::*;
use rsa::RsaPrivateKey;
use rsa::RsaPublicKey;
use rsa::pkcs1v15::Signature;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs1v15::VerifyingKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::pkcs8::DecodePublicKey;
use rsa::signature::SignatureEncoding;
use rsa::signature::Signer;
use rsa::signature::Verifier;
use sha2::Digest;
use sha2::Sha256;
use sha2::Sha512;
use std::collections::BTreeMap;
use std::io::Cursor;
use std::io::Write;
use x509_cert::Certificate;
use x509_cert::der::Encode;

/// A Tizen web package, a `.wgt`: a zip of its files, signed by its author
/// and then by its distributor, each a W3C widget digital signature.
///
/// Every step is reproducible: the files are ordered by path, stored
/// uncompressed with a fixed time, and RSASSA-PKCS1-v1_5 draws no
/// randomness, so the same files and signers always make the same bytes.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TizenPackage {
	/// Each file by its path within the package.
	files: BTreeMap<String, Vec<u8>>,
}

impl TizenPackage {
	/// The package with `data` at `path`, a forward slashed path within it.
	pub fn with_file(
		mut self,
		path: impl Into<String>,
		data: impl Into<Vec<u8>>,
	) -> Self {
		self.files.insert(path.into(), data.into());
		self
	}

	/// The file at `path`.
	pub fn file(&self, path: &str) -> Option<&[u8]> {
		self.files.get(path).map(Vec::as_slice)
	}

	/// Sign as the author, then as the distributor, whose signature covers
	/// the author's. An earlier signature is replaced.
	pub fn sign(
		mut self,
		author: &TizenSigner,
		distributor: &TizenSigner,
	) -> Result<Self> {
		for role in [SignatureRole::Author, SignatureRole::Distributor] {
			self.files.remove(role.path());
		}
		for (role, signer) in [
			(SignatureRole::Author, author),
			(SignatureRole::Distributor, distributor),
		] {
			let signature = role.sign(&self.files, signer)?;
			self.files.insert(role.path().into(), signature.into());
		}
		self.xok()
	}

	/// The package as a `.wgt`.
	pub fn to_wgt(&self) -> Result<Vec<u8>> {
		// the zip epoch, `DateTime`'s default
		let options = zip::write::SimpleFileOptions::default()
			.compression_method(zip::CompressionMethod::Stored)
			.last_modified_time(zip::DateTime::default())
			.unix_permissions(0o644);
		let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
		for (path, data) in &self.files {
			writer.start_file(path.as_str(), options)?;
			writer.write_all(data)?;
		}
		writer.finish()?.into_inner().xok()
	}
}

/// A key that signs a [`TizenPackage`] and the certificates vouching for it,
/// its own first and then its issuer's.
///
/// [`Debug`] never prints the key.
#[derive(Clone)]
pub struct TizenSigner {
	key: RsaPrivateKey,
	chain: Vec<Certificate>,
}

impl core::fmt::Debug for TizenSigner {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("TizenSigner").finish_non_exhaustive()
	}
}

impl TizenSigner {
	/// The signer a PEM bundle holds, ie a secrets record: a PKCS#8
	/// `PRIVATE KEY`, its `CERTIFICATE`, then its issuer's. Refuses a
	/// certificate of another key, or one the next did not sign.
	pub fn from_pem(pem: &str) -> Result<Self> {
		let certificates = pem
			.find("-----BEGIN CERTIFICATE-----")
			.ok_or_else(|| bevyhow!("the signer's PEM holds no certificate"))?;
		let (key, chain) = pem.split_at(certificates);
		let key = RsaPrivateKey::from_pkcs8_pem(key.trim())?;
		let chain = Certificate::load_pem_chain(chain.as_bytes())?;
		let public = rsa::pkcs8::EncodePublicKey::to_public_key_der(
			&key.to_public_key(),
		)?;
		let certified = chain[0]
			.tbs_certificate()
			.subject_public_key_info()
			.to_der()?;
		if certified != public.as_bytes() {
			bevybail!("the signer's certificate is not of its key");
		}
		for pair in chain.windows(2) {
			let issuer = pair[0].tbs_certificate().issuer();
			let subject = pair[1].tbs_certificate().subject();
			if issuer != subject {
				bevybail!(
					"the signer's chain is broken: `{issuer}` issued a certificate followed by `{subject}`'s"
				);
			}
			// an authority replaced under the same name has another key
			if !Self::issued(&pair[1], &pair[0])? {
				bevybail!(
					"the signer's chain is broken: `{issuer}` issued a certificate by another key than the one following it"
				);
			}
		}
		Self { key, chain }.xok()
	}

	/// Whether `authority`'s key signed `certificate`.
	fn issued(
		authority: &Certificate,
		certificate: &Certificate,
	) -> Result<bool> {
		let key = RsaPublicKey::from_public_key_der(
			&authority
				.tbs_certificate()
				.subject_public_key_info()
				.to_der()?,
		)?;
		let message = certificate.tbs_certificate().to_der()?;
		let signature =
			Signature::try_from(certificate.signature().raw_bytes())?;
		// the RFC 4055 names of RSASSA-PKCS1-v1_5 by its digest
		match certificate.signature_algorithm().oid.to_string().as_str() {
			"1.2.840.113549.1.1.11" => VerifyingKey::<Sha256>::new(key)
				.verify(&message, &signature)
				.is_ok(),
			"1.2.840.113549.1.1.13" => VerifyingKey::<Sha512>::new(key)
				.verify(&message, &signature)
				.is_ok(),
			other => bevybail!(
				"a certificate is signed by the unsupported algorithm `{other}`"
			),
		}
		.xok()
	}

	/// The certificates, its own first.
	pub fn chain(&self) -> &[Certificate] { &self.chain }

	/// The RSASSA-PKCS1-v1_5 signature of `message`'s SHA-512.
	fn sign(&self, message: &[u8]) -> Vec<u8> {
		SigningKey::<Sha512>::new(self.key.clone())
			.sign(message)
			.to_vec()
	}
}

/// Who a signature of a [`TizenPackage`] speaks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignatureRole {
	/// Who made it, signing its files.
	Author,
	/// Who may install it and where, signing its files and the author's
	/// signature.
	Distributor,
}

impl SignatureRole {
	const XMLDSIG: &'static str = "http://www.w3.org/2000/09/xmldsig#";

	/// The signature's file.
	fn path(self) -> &'static str {
		match self {
			Self::Author => "author-signature.xml",
			Self::Distributor => "signature1.xml",
		}
	}

	/// The signature element's id.
	fn id(self) -> &'static str {
		match self {
			Self::Author => "AuthorSignature",
			Self::Distributor => "DistributorSignature",
		}
	}

	/// The role's name in the widget signature vocabulary.
	fn name(self) -> &'static str {
		match self {
			Self::Author => "author",
			Self::Distributor => "distributor",
		}
	}

	/// The signature document over `files`.
	///
	/// What is digested and signed is an element's canonical form, so each
	/// is written canonical, no empty tag shortened, and only gains the
	/// namespace it inherits in the document.
	fn sign(
		self,
		files: &BTreeMap<String, Vec<u8>>,
		signer: &TizenSigner,
	) -> Result<String> {
		let properties = self.properties();
		let references = files
			.iter()
			.map(|(path, data)| {
				Self::reference(&Self::percent_encode(path), "", data)
			})
			.chain([Self::reference(
				"#prop",
				"<Transforms>\n<Transform Algorithm=\"http://www.w3.org/2006/12/xml-c14n11\"></Transform>\n</Transforms>\n",
				Self::canonical(&properties, "Object").as_bytes(),
			)])
			.collect::<String>();
		let signed_info = format!(
			"<SignedInfo>\n\
			 <CanonicalizationMethod Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"></CanonicalizationMethod>\n\
			 <SignatureMethod Algorithm=\"http://www.w3.org/2001/04/xmldsig-more#rsa-sha512\"></SignatureMethod>\n\
			 {references}</SignedInfo>"
		);
		let signature = Self::base64(
			&signer
				.sign(Self::canonical(&signed_info, "SignedInfo").as_bytes()),
		);
		let certificates = signer
			.chain
			.iter()
			.map(|certificate| {
				format!(
					"<X509Certificate>\n{}\n</X509Certificate>\n",
					Self::base64(&certificate.to_der()?)
				)
				.xok()
			})
			.collect::<Result<String>>()?;
		format!(
			"<Signature xmlns=\"{}\" Id=\"{}\">\n{signed_info}\n\
			 <SignatureValue>\n{signature}\n</SignatureValue>\n\
			 <KeyInfo>\n<X509Data>\n{certificates}</X509Data>\n</KeyInfo>\n\
			 {properties}\n</Signature>\n",
			Self::XMLDSIG,
			self.id(),
		)
		.xok()
	}

	/// What the signature says of itself: the profile it follows, its role
	/// and an empty identifier.
	fn properties(self) -> String {
		const WIDGETS: &str = "http://www.w3.org/ns/widgets-digsig";
		let id = self.id();
		let name = self.name();
		format!(
			"<Object Id=\"prop\"><SignatureProperties xmlns:dsp=\"http://www.w3.org/2009/xmldsig-properties\">\
			 <SignatureProperty Id=\"profile\" Target=\"#{id}\"><dsp:Profile URI=\"{WIDGETS}#profile\"></dsp:Profile></SignatureProperty>\
			 <SignatureProperty Id=\"role\" Target=\"#{id}\"><dsp:Role URI=\"{WIDGETS}#role-{name}\"></dsp:Role></SignatureProperty>\
			 <SignatureProperty Id=\"identifier\" Target=\"#{id}\"><dsp:Identifier></dsp:Identifier></SignatureProperty>\
			 </SignatureProperties></Object>"
		)
	}

	/// `xml`'s canonical form, a `tag` element of a signature document: the
	/// namespace it inherits there declared on it.
	fn canonical(xml: &str, tag: &str) -> String {
		xml.replacen(
			&format!("<{tag}"),
			&format!("<{tag} xmlns=\"{}\"", Self::XMLDSIG),
			1,
		)
	}

	/// A reference to `uri`, whose `data` it digests.
	fn reference(uri: &str, transforms: &str, data: &[u8]) -> String {
		format!(
			"<Reference URI=\"{uri}\">\n{transforms}\
			 <DigestMethod Algorithm=\"http://www.w3.org/2001/04/xmlenc#sha512\"></DigestMethod>\n\
			 <DigestValue>{}</DigestValue>\n</Reference>\n",
			Self::base64(&Sha512::digest(data))
		)
	}

	/// Base64 in lines of 76 characters.
	fn base64(bytes: &[u8]) -> String {
		base64::engine::general_purpose::STANDARD
			.encode(bytes)
			.as_bytes()
			.chunks(76)
			.map(String::from_utf8_lossy)
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// `path` as a reference names it, every byte but an unreserved one
	/// percent encoded, a slash too.
	fn percent_encode(path: &str) -> String {
		path.bytes()
			.map(|byte| match byte {
				b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => {
					char::from(byte).to_string()
				}
				b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
				_ => format!("%{byte:02X}"),
			})
			.collect()
	}
}

#[cfg(test)]
pub(crate) mod test {
	use super::*;
	use rsa::pkcs8::EncodePrivateKey;
	use std::str::FromStr;
	use x509_cert::TbsCertificate;
	use x509_cert::builder::Builder;
	use x509_cert::builder::CertificateBuilder;
	use x509_cert::builder::profile::BuilderProfile;
	use x509_cert::der::EncodePem;
	use x509_cert::der::pem::LineEnding;
	use x509_cert::ext::Extension;
	use x509_cert::name::Name;
	use x509_cert::spki::SubjectPublicKeyInfoOwned;
	use x509_cert::spki::SubjectPublicKeyInfoRef;

	/// A certificate of `subject` by `issuer`, no extension.
	struct Issued {
		subject: Name,
		issuer: Name,
	}

	impl BuilderProfile for Issued {
		fn get_issuer(&self, _subject: &Name) -> Name { self.issuer.clone() }
		fn get_subject(&self) -> Name { self.subject.clone() }
		fn build_extensions(
			&self,
			_spk: SubjectPublicKeyInfoRef<'_>,
			_issuer_spk: SubjectPublicKeyInfoRef<'_>,
			_tbs: &TbsCertificate,
		) -> x509_cert::builder::Result<Vec<Extension>> {
			Ok(default())
		}
	}

	fn key() -> RsaPrivateKey {
		RsaPrivateKey::new(&mut SecureRandom::new().unwrap(), 2048).unwrap()
	}

	/// `subject`'s certificate of `key`, by `issuer`, as PEM.
	fn certify(
		(subject, key): (&str, &RsaPrivateKey),
		(issuer, issuer_key): (&str, &RsaPrivateKey),
	) -> String {
		CertificateBuilder::new(
			Issued {
				subject: Name::from_str(subject).unwrap(),
				issuer: Name::from_str(issuer).unwrap(),
			},
			1u32.into(),
			x509_cert::time::Validity::from_now(Duration::from_secs(3600))
				.unwrap(),
			SubjectPublicKeyInfoOwned::from_key(&key.to_public_key()).unwrap(),
		)
		.unwrap()
		.build::<_, Signature>(&SigningKey::<Sha512>::new(issuer_key.clone()))
		.unwrap()
		.to_pem(LineEnding::LF)
		.unwrap()
	}

	/// A signer's PEM bundle under a test authority of its own.
	pub(crate) fn signer_pem() -> String {
		let (authority, own) = (key(), key());
		[
			own.to_pkcs8_pem(LineEnding::LF).unwrap().to_string(),
			certify(("CN=signer", &own), ("CN=authority", &authority)),
			certify(("CN=authority", &authority), ("CN=authority", &authority)),
		]
		.concat()
	}

	/// The text between `open` and `close`, each time it occurs.
	fn between<'a>(text: &'a str, open: &str, close: &str) -> Vec<&'a str> {
		text.split(open)
			.skip(1)
			.filter_map(|rest| rest.split_once(close))
			.map(|(inner, _)| inner)
			.collect()
	}

	fn decode(text: &str) -> Vec<u8> {
		base64::engine::general_purpose::STANDARD
			.decode(text.replace('\n', ""))
			.unwrap()
	}

	/// Check `role`'s signature by the certificates it carries, against
	/// `signer`'s chain, each a digest of the file it names.
	fn verify(
		package: &TizenPackage,
		role: SignatureRole,
		signer: &TizenSigner,
	) {
		let xml =
			String::from_utf8(package.file(role.path()).unwrap().to_vec())
				.unwrap();
		// the chain is the signer's, each certificate signed by the next
		let chain = between(&xml, "<X509Certificate>", "</X509Certificate>")
			.into_iter()
			.map(|text| {
				<Certificate as x509_cert::der::Decode>::from_der(&decode(text))
					.unwrap()
			})
			.collect::<Vec<_>>();
		chain.as_slice().xpect_eq(signer.chain());
		let verifier = |certificate: &Certificate| {
			certificate
				.tbs_certificate()
				.subject_public_key_info()
				.to_der()
				.unwrap()
				.xmap(|der| {
					rsa::RsaPublicKey::from_public_key_der(&der).unwrap()
				})
				.xmap(VerifyingKey::<Sha512>::new)
		};
		verifier(&chain[1])
			.verify(
				&chain[0].tbs_certificate().to_der().unwrap(),
				&Signature::try_from(chain[0].signature().raw_bytes()).unwrap(),
			)
			.unwrap();
		// the leaf signed the canonical signed info
		let signed_info = format!(
			"<SignedInfo xmlns=\"http://www.w3.org/2000/09/xmldsig#\">{}</SignedInfo>",
			between(&xml, "<SignedInfo>", "</SignedInfo>")[0]
		);
		let value = between(&xml, "<SignatureValue>", "</SignatureValue>")[0];
		verifier(&chain[0])
			.verify(
				signed_info.as_bytes(),
				&Signature::try_from(decode(value).as_slice()).unwrap(),
			)
			.unwrap();
		// and every reference but the properties is its file's digest
		for reference in between(&xml, "<Reference URI=\"", "</Reference>") {
			let (uri, rest) = reference.split_once('"').unwrap();
			if uri == "#prop" {
				continue;
			}
			let path = uri.replace("%2F", "/").replace("%20", " ");
			decode(between(rest, "<DigestValue>", "</DigestValue>")[0])
				.xpect_eq(
					Sha512::digest(package.file(&path).unwrap()).to_vec(),
				);
		}
	}

	fn package() -> TizenPackage {
		TizenPackage::default()
			.with_file("config.xml", "<widget/>")
			.with_file("js/the shell.js", "run()")
	}

	#[beet::test]
	fn signs_as_author_then_distributor() {
		let [author, distributor] =
			[(), ()].map(|_| TizenSigner::from_pem(&signer_pem()).unwrap());
		let signed = package().sign(&author, &distributor).unwrap();
		verify(&signed, SignatureRole::Author, &author);
		verify(&signed, SignatureRole::Distributor, &distributor);
		let uris = |role: SignatureRole| {
			between(
				core::str::from_utf8(signed.file(role.path()).unwrap())
					.unwrap(),
				"<Reference URI=\"",
				"\"",
			)
			.join(" ")
		};
		uris(SignatureRole::Author)
			.xpect_eq("config.xml js%2Fthe%20shell.js #prop");
		uris(SignatureRole::Distributor).xpect_eq(
			"author-signature.xml config.xml js%2Fthe%20shell.js #prop",
		);
		// signing again replaces both, to the same bytes
		signed
			.clone()
			.sign(&author, &distributor)
			.unwrap()
			.to_wgt()
			.unwrap()
			.xpect_eq(signed.to_wgt().unwrap());
	}

	/// The digests every package Samsung's own tools sign carries, which
	/// depend on the role alone.
	#[beet::test]
	fn digests_properties_as_samsung_does() {
		let digest = |role: SignatureRole| {
			SignatureRole::canonical(&role.properties(), "Object")
				.xmap(|xml| SignatureRole::base64(&Sha512::digest(xml)))
				.replace('\n', "")
		};
		digest(SignatureRole::Author).xpect_eq("aXbSAVgmAz0GsBUeZ1UmNDRrxkWhDUVGb45dZcNRq429wX3X+x6kaXT3NdNDTSNVTU+ypkysPMGvQY10fG1EWQ==");
		digest(SignatureRole::Distributor).xpect_eq("/r5npk2VVA46QFJnejgONBEh4BWtjrtu9x/IFeLksjWyGmB/cMWKSJWQl7aU3YRQRZ3AesG8gF7qGyvKX9Snig==");
	}

	#[beet::test]
	fn refuses_a_broken_signer() {
		let [one, other] = [(), ()].map(|_| signer_pem());
		let (key, _) = one.split_once("-----BEGIN CERTIFICATE").unwrap();
		let (_, chain) = other.split_once("-----BEGIN CERTIFICATE").unwrap();
		TizenSigner::from_pem(&format!("{key}-----BEGIN CERTIFICATE{chain}"))
			.unwrap_err()
			.to_string()
			.xpect_contains("not of its key");
		TizenSigner::from_pem(key)
			.unwrap_err()
			.to_string()
			.xpect_contains("no certificate");
		// an authority of the same name, another key
		let split = |pem: &str| {
			pem.rfind("-----BEGIN CERTIFICATE")
				.map(|start| {
					(pem[..start].to_string(), pem[start..].to_string())
				})
				.unwrap()
		};
		TizenSigner::from_pem(&format!("{}{}", split(&one).0, split(&other).1))
			.unwrap_err()
			.to_string()
			.xpect_contains("by another key");
	}
}
