use crate::prelude::*;
use beet::prelude::*;

/// Packs the kiosk's shell into a `.wgt` signed by the author and
/// distributor its declaration names, into `out/tizen/kiosk.wgt`.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TizenKioskBuild(
	/// Build a second time, refusing a package that differs.
	#[param]
	twice: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let kiosk = TizenKiosk::of(&cx.caller).await?;
	let wgt = build(&cx.caller, &kiosk).await?;
	if twice && build(&cx.caller, &kiosk).await? != wgt {
		bevybail!("the second build differs from the first");
	}
	let path = AbsPath::new(TizenKiosk::WGT)?;
	fs_ext::write_async(&path, &wgt).await?;
	format!(
		"{} {} to {path}, {} bytes, sha256 {}\n",
		kiosk.application(),
		kiosk.version,
		wgt.len(),
		digest_ext::hex::<sha2::Sha256>(&wgt)
	)
	.xok()
}

/// Builds the kiosk and installs it on the TV over sdb, a higher version
/// over the last. Refuses a TV whose developer mode does not name this
/// host, with the steps that turn it on. Without `--execute` it only prints
/// what it would do.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TizenKioskInstall(
	/// Push and install the package. Without it the route only prints the
	/// steps.
	#[param]
	execute: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let tv = TizenTv::of(&cx.caller).await?;
	let kiosk = TizenKiosk::of(&cx.caller).await?;
	tv.require_developer_mode().await?;
	let wgt = build(&cx.caller, &kiosk).await?;
	let mut sdb = tv.sdb().await?;
	let target = format!("{}/kiosk.wgt", sdb.tools_folder().await?);
	let command = format!("0 vd_appinstall {} {target}", kiosk.package);
	if !execute {
		return format!(
			"dry run, nothing is changed, `--execute` runs:\n  push {} bytes to {target}\n  shell {command}\n",
			wgt.len()
		)
		.xok();
	}
	sdb.push(&target, &wgt, 0).await?;
	let out = sdb.app_command(&command).await?;
	if !out.contains("install completed") {
		bevybail!("the TV did not install the kiosk:\n{}", out.trim());
	}
	format!("installed {} {}\n", kiosk.application(), kiosk.version).xok()
}

/// Shows `--url` in the kiosk, the page it then reopens, no reinstall. Without
/// `--url` it brings the kiosk to the front on the last one. The TV must be on.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TizenKioskLaunch(
	/// The page to show, ie `http://192.168.1.10:8080`.
	#[param]
	url: Option<String>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let tv = TizenTv::of(&cx.caller).await?;
	let kiosk = TizenKiosk::of(&cx.caller).await?;
	tv.require_developer_mode().await?;
	let Some(url) = url else {
		kiosk.open(&tv).await?;
		return format!("launched {}\n", kiosk.application()).xok();
	};
	kiosk.show(&tv, &url).await?;
	format!("launched {} on {url}\n", kiosk.application()).xok()
}

/// Has Samsung's signing service certify the kiosk's author, and its
/// distributor for this one TV, sealing each new key and its chain as the
/// record its declaration names.
///
/// The operator signs in to their Samsung account in a browser and pastes
/// the json the page ends on, which is used once and never kept. A sealed
/// author is kept, since the TV takes updates from no other. Run it again to
/// renew the distributor, or for a TV factory reset under a new device id.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TizenKioskCert(
	/// Print the requests, asking for no sign-in and sending nothing.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let duid = TizenTv::of(&cx.caller).await?.duid().await?;
	let kiosk = TizenKiosk::of(&cx.caller).await?;
	let handle = SecretsHandle::resolve(&cx.caller, None).await?;
	let identity = AgeIdentityFile::require()?;
	let mut document = handle.read_or_new().await?;
	let kept = document.group_of(&kiosk.author).is_some();
	let mut out = String::new();
	let mut wanted = Vec::new();
	if kept {
		out.push_str(&format!("{} is sealed already, kept\n", kiosk.author));
	} else {
		wanted.push((&kiosk.author, TizenCertificate::Author));
	}
	wanted.push((&kiosk.distributor, TizenCertificate::Distributor { duid }));
	if dry_run {
		for (record, certificate) in &wanted {
			out.push_str(&format!("{record}:\n{}", certificate.render()));
		}
		return out.xok();
	}
	let sign_in = OperatorPrompt::ask(OperatorAsk::secret_line(
		"a Samsung sign-in",
		format!(
			"Sign in at {}\nthen paste the json it ends on: ",
			SamsungSignIn::URL
		),
	))
	.await?
	.xmap(|json| SamsungSignIn::parse(&json))?;
	for (record, certificate) in wanted {
		let bundle = certificate.issue(&sign_in).await?;
		let expires = TizenSigner::from_pem(bundle.expose())?
			.expires()
			.map(|expires| Timestamp::from_secs(expires.as_secs() as i64));
		let group = document
			.group_of(record)
			.cloned()
			.unwrap_or_else(|| SecretsDocument::DEFAULT_GROUP.into());
		document.set(
			&identity,
			&group,
			record,
			bundle.expose(),
			SecretRecord {
				role: Some(SecretRole::EnvVar),
				note: Some("signs the TV's kiosk, from `kiosk-cert`".into()),
				expires,
				..default()
			},
		)?;
		// each as it is issued, so a refusal after it loses nothing
		handle.write(&document).await?;
		out.push_str(&format!("sealed {record} in {}\n", handle.describe()));
	}
	out.xok()
}

/// The nearest declarations' signed package, as a `.wgt`.
async fn build(entity: &AsyncEntity, kiosk: &TizenKiosk) -> Result<Vec<u8>> {
	let author = required_secret(entity, &kiosk.author).await?;
	let distributor = required_secret(entity, &kiosk.distributor).await?;
	kiosk
		.package()?
		.sign(
			&TizenSigner::from_pem(author.expose())?,
			&TizenSigner::from_pem(distributor.expose())?,
		)?
		.to_wgt()
}
