use crate::prelude::*;
use beet::prelude::*;

/// The kiosk APK, GeckoView showing one page through an authenticated
/// proxy: its build's pins and the secrets it is signed and provisioned
/// with, authored once in `android/kiosk/kiosk.bsx` around a board's verbs,
/// which resolve it by ancestry. Its [`BuildContainer`] and its
/// [`SourceRole::Gradle`], [`SourceRole::AndroidPlatform`] and
/// [`SourceRole::AndroidBuildTools`] [`ImageSource`] children are the
/// build's inputs, every other dependency pinned by the project's own
/// `gradle/verification-metadata.xml`.
///
/// ```bsx
/// <KioskApk signing_key="KIOSK_SIGNING_KEY" proxy_password="KIOSK_PROXY_PASSWORD" proxy_username="kiosk" proxy_realm="proxy">
/// 	<ImageSource role="Gradle" url="https://services.gradle.org/distributions/gradle-9.9.4-bin.zip" rev="9.9.4" sha256="b2e9488498a2495d12f499d55c9a16fc48b1961ef051d384e13276e333de9f9b" license="Apache-2.0"/>
/// 	<slot/>
/// </KioskApk>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct KioskApk {
	/// The secrets record holding the base64 PKCS#8 RSA key the APK is
	/// signed with.
	pub signing_key: SmolStr,
	/// The secrets record holding the kiosk's password for its proxy.
	pub proxy_password: SmolStr,
	/// The user the kiosk answers its proxy's challenge as.
	pub proxy_username: SmolStr,
	/// The protection space the proxy hashes the credential in.
	pub proxy_realm: SmolStr,
}

impl KioskApk {
	/// Where a build leaves the signed APK, relative to the repository.
	pub const APK: &'static str = "out/kiosk/kiosk.apk";
	/// The roles a kiosk build takes, each exactly once.
	const ROLES: [SourceRole; 3] = [
		SourceRole::Gradle,
		SourceRole::AndroidPlatform,
		SourceRole::AndroidBuildTools,
	];

	/// The nearest declaration above `entity`.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<AncestorQuery<&Self>, _>(|entity, kiosks| {
				kiosks.get(entity).cloned()
			})
			.await?
	}

	/// The record `label` in the nearest secrets store above `entity`,
	/// required, its absence naming the record to set.
	pub async fn secret(
		entity: &AsyncEntity,
		label: &str,
	) -> Result<SecretValue> {
		let id = entity.id();
		let owned = label.to_string();
		let secret = entity
			.world()
			.with(move |world| StoredSecret::nearest(world, id, &owned))
			.await
			.required(format!("set it with `just cli secrets/set {label}`"));
		secret
			.get()
			.await?
			.ok_or_else(|| bevyhow!("no `{label}` in {}", secret.describe()))
	}
}

/// How the kiosk reaches its page: the proxy, by an IPv4 address since the
/// board resolves no names, and the credential it answers the proxy's `407`
/// with, sent at provisioning as its launch's extras. [`Debug`] never
/// prints the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KioskLogin {
	/// The proxy's address.
	pub host: std::net::Ipv4Addr,
	/// The proxy's port.
	pub port: u16,
	/// The user the kiosk answers as.
	pub username: SmolStr,
	/// The kiosk's password.
	pub password: SecretValue,
}

impl KioskLogin {
	/// The login for the proxy at `proxy`, ie `192.168.4.1:8342`, refusing
	/// a name, a missing port, or a username or password with any character
	/// the board's shell could read as more than a word.
	pub fn new(
		proxy: &str,
		username: impl Into<SmolStr>,
		password: SecretValue,
	) -> Result<Self> {
		let Some((host, port)) =
			proxy.rsplit_once(':').and_then(|(host, port)| {
				Some((host.parse().ok()?, port.parse().ok()?))
			})
		else {
			bevybail!(
				"`{proxy}` is not an IPv4 address and port, ie `192.168.4.1:8342`"
			);
		};
		let username = username.into();
		let word = |value: &str| {
			!value.is_empty()
				&& value
					.chars()
					.all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch))
		};
		if !word(&username) {
			bevybail!(
				"the kiosk's proxy username `{username}` is not a plain word"
			);
		}
		if !word(password.expose()) {
			bevybail!(
				"the kiosk's proxy password is not a plain word of letters, digits, `.`, `_` and `-`"
			);
		}
		Self {
			host,
			port,
			username,
			password,
		}
		.xok()
	}

	/// The login for the proxy at `proxy` with the credential of the
	/// [`KioskApk`] above `entity`.
	pub async fn of(entity: &AsyncEntity, proxy: &str) -> Result<Self> {
		let kiosk = KioskApk::of(entity).await?;
		let password = KioskApk::secret(entity, &kiosk.proxy_password).await?;
		Self::new(proxy, kiosk.proxy_username, password)
	}

	/// The `am start` extras the kiosk reads its proxy and credential from.
	pub fn extras(&self) -> Vec<String> {
		[
			("proxy_host", self.host.to_string()),
			("proxy_port", self.port.to_string()),
			("proxy_username", self.username.to_string()),
			("proxy_password", self.password.expose().to_string()),
		]
		.into_iter()
		.flat_map(|(key, value)| ["--es".to_string(), key.to_string(), value])
		.collect()
	}
}

/// A kiosk build's pinned inputs, validated before anything is fetched: its
/// container and one pinned file per [`KioskApk`] role.
#[derive(Debug, Clone, PartialEq)]
pub struct KioskPins {
	container: BuildContainer,
	/// One per role, sorted by role.
	sources: Vec<ImageSource>,
}

impl KioskPins {
	/// The pins of the nearest [`KioskApk`] above `entity`, its children.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<(
				AncestorQuery<&KioskApk>,
				Query<&Children>,
				Query<&ImageSource>,
				Query<&BuildContainer>,
			), _>(|entity, (kiosks, children, sources, containers)| {
				let inputs = children
					.get(kiosks.get_entity(entity)?)
					.into_iter()
					.flatten()
					.copied()
					.collect::<Vec<_>>();
				Self::new(
					inputs
						.iter()
						.filter_map(|child| containers.get(*child).ok())
						.cloned()
						.collect(),
					inputs
						.iter()
						.filter_map(|child| sources.get(*child).ok())
						.cloned()
						.collect(),
				)
			})
			.await?
	}

	/// Refuses no container or several, a malformed one, a role missing,
	/// declared twice or not a kiosk's, and a source not pinned by sha256.
	pub fn new(
		mut containers: Vec<BuildContainer>,
		mut sources: Vec<ImageSource>,
	) -> Result<Self> {
		let container = match containers.len() {
			1 => containers.remove(0),
			count => bevybail!(
				"the kiosk declares {count} build containers, expected one"
			),
		};
		container.validate()?;
		for source in &sources {
			source.validate()?;
			if !KioskApk::ROLES.contains(&source.role) {
				bevybail!("the kiosk takes no {:?} source", source.role);
			}
			if source.sha256.is_none() {
				bevybail!(
					"the kiosk's {:?} source `{}` is not pinned by sha256",
					source.role,
					source.url
				);
			}
		}
		for role in KioskApk::ROLES {
			let count =
				sources.iter().filter(|source| source.role == role).count();
			if count != 1 {
				bevybail!(
					"the kiosk declares {count} {role:?} sources, expected one"
				);
			}
		}
		sources.sort_by_key(|source| source.role);
		Self { container, sources }.xok()
	}

	/// The environment `android/kiosk/build.sh` reads: the container, and
	/// each input's url, version, sha256 and license under its role's
	/// [`SourceRole::env_prefix`].
	pub fn env(&self) -> Vec<(SmolStr, SmolStr)> {
		let mut env = vec![
			("CONTAINER_BASE".into(), self.container.base().into()),
			("DEBIAN_SNAPSHOT".into(), self.container.snapshot.clone()),
		];
		for source in &self.sources {
			let prefix = source.role.env_prefix();
			env.extend([
				(format!("{prefix}_URL").into(), source.url.clone()),
				(format!("{prefix}_VERSION").into(), source.rev.clone()),
				(
					format!("{prefix}_SHA256").into(),
					source.sha256.clone().unwrap_or_default(),
				),
				(format!("{prefix}_LICENSE").into(), source.license.clone()),
			]);
		}
		env
	}
}

/// Builds the kiosk APK rootless in its pinned container and signs it with
/// the key in the secrets document, every pin taken from its declaration,
/// into `out/kiosk/kiosk.apk`. A declaration with an unpinned input is
/// refused before anything is fetched.
#[action(route = "kiosk-build")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn KioskBuild(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	/// Build a second time from nothing but the fetched inputs, refusing an
	/// APK that differs.
	#[param]
	twice: bool,
	/// Record the checksums of everything Gradle resolves in
	/// `android/kiosk/gradle/verification-metadata.xml`, the one way that
	/// file changes, for review.
	#[param]
	write_verification_metadata: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let kiosk = KioskApk::of(&cx.caller).await?;
	let pins = KioskPins::of(&cx.caller).await?;
	let args = [
		twice.then_some("--twice"),
		write_verification_metadata.then_some("--write-verification-metadata"),
	]
	.into_iter()
	.flatten()
	.map(SmolStr::new);
	let run = ImageRun::with_env(ImageScript::KioskApk, args, pins.env());
	if dry_run {
		return format!(
			"{}the signing key, `{}`, on stdin\n",
			run.render(),
			kiosk.signing_key
		)
		.xok();
	}
	let key = KioskApk::secret(&cx.caller, &kiosk.signing_key).await?;
	run.with_input(key).dispatch(false).await
}

/// Serves beet's forward proxy on this machine's loopback to the kiosk on
/// the board over `adb reverse`, so the board reaches it with every network
/// off: the port mapped, the kiosk restarted so its first request crosses
/// the proxy, each tunnel logged as it ends, until `--seconds` pass, then
/// the mapping removed. The proxy admits the kiosk's credential alone, to
/// public hosts on `443`. Without `--execute` it only prints each step.
#[action(route = "kiosk-proxy")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn KioskProxy(
	/// The port on both ends, the proxy port the kiosk was provisioned with,
	/// `8342` when absent.
	#[param]
	port: Option<u16>,
	/// How long to serve, `120` when absent.
	#[param]
	seconds: Option<u64>,
	/// Map the port, restart the kiosk and serve. Without it the route only
	/// prints them.
	#[param]
	execute: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let port = port.unwrap_or(DEFAULT_PROXY_PORT);
	let seconds = seconds.unwrap_or(120);
	let stock = StockAndroid::of(&cx.caller).await?;
	let Some(activity) = stock.kiosk.clone() else {
		bevybail!("refused: the board declares no `kiosk` activity");
	};
	AndroidOp::check_component(&activity)?;
	let kiosk = KioskApk::of(&cx.caller).await?;
	let transport = AdbTransport::find(&stock).await?;
	let mapping = format!("tcp:{port}");
	let map = ["reverse", mapping.as_str(), mapping.as_str()];
	let restart = ["shell", "am", "start", "-S", "-n", activity.as_str()];
	let unmap = ["reverse", "--remove", mapping.as_str()];
	if !execute {
		return [
			"dry run, nothing is changed, `--execute` runs:".to_string(),
			format!("serve the proxy on 127.0.0.1:{port} for {seconds} s"),
			format!("  adb -t {} {}", transport.id(), map.join(" ")),
			format!("  adb -t {} {}", transport.id(), restart.join(" ")),
			format!("  adb -t {} {}", transport.id(), unmap.join(" ")),
		]
		.join("\n")
		.xmap(|out| format!("{out}\n"))
		.xok();
	}
	let password = KioskApk::secret(&cx.caller, &kiosk.proxy_password).await?;
	let proxy = ForwardProxy::new(DigestCredential::new(
		&kiosk.proxy_username,
		&kiosk.proxy_realm,
		password.expose(),
	))?;
	let listener =
		AsyncIoListener::bind(StreamAddr::from(([127, 0, 0, 1], port)))?;
	info!("proxy listening on 127.0.0.1:{port}");
	transport.command(map).run_async_stdout().await?;
	// serve, then unmap however serving ended
	let served = async {
		transport.command(restart).run_async_stdout().await?;
		beet::exports::futures_lite::future::or(
			proxy.serve(&listener, &AsyncIoDialer),
			async {
				time_ext::sleep_secs(seconds).await;
				Ok(())
			},
		)
		.await
	}
	.await;
	let unmapped = transport.command(unmap).run_async_stdout().await;
	served?;
	unmapped?;
	format!("served the kiosk for {seconds} s, then removed the mapping\n")
		.xok()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	fn container() -> BuildContainer {
		BuildContainer {
			image: "docker.io/library/debian".into(),
			digest: format!("sha256:{}", "a".repeat(64)).into(),
			snapshot: "20261215T000000Z".into(),
		}
	}

	fn source(role: SourceRole, file: &str) -> ImageSource {
		ImageSource {
			role,
			url: format!("https://example.org/1/{file}").into(),
			rev: "1".into(),
			sha256: Some("b".repeat(64).into()),
			license: "Apache-2.0".into(),
		}
	}

	fn sources() -> Vec<ImageSource> {
		vec![
			source(SourceRole::AndroidBuildTools, "build-tools.zip"),
			source(SourceRole::Gradle, "gradle.zip"),
			source(SourceRole::AndroidPlatform, "platform.zip"),
		]
	}

	#[beet::test]
	fn passes_every_pin() {
		let env = KioskPins::new(vec![container()], sources()).unwrap().env();
		let get = |key: &str| {
			env.iter()
				.find(|(name, _)| name == key)
				.map(|(_, value)| value.to_string())
		};
		get("CONTAINER_BASE")
			.unwrap()
			.xpect_starts_with("docker.io/library/debian@sha256:");
		get("GRADLE_URL")
			.unwrap()
			.xpect_eq("https://example.org/1/gradle.zip");
		get("ANDROID_PLATFORM_SHA256")
			.unwrap()
			.xpect_eq("b".repeat(64));
		get("ANDROID_BUILD_TOOLS_VERSION").unwrap().xpect_eq("1");
	}

	#[beet::test]
	fn refuses_unpinned_or_missing_inputs() {
		let mut unpinned = sources();
		unpinned[0].sha256 = None;
		KioskPins::new(vec![container()], unpinned)
			.unwrap_err()
			.to_string()
			.xpect_contains("not pinned by sha256");
		let mut missing = sources();
		missing.pop();
		KioskPins::new(vec![container()], missing)
			.unwrap_err()
			.to_string()
			.xpect_contains("0 AndroidPlatform sources");
		let mut foreign = sources();
		foreign.push(source(SourceRole::Kernel, "linux.tar.xz"));
		KioskPins::new(vec![container()], foreign)
			.unwrap_err()
			.to_string()
			.xpect_contains("takes no Kernel source");
		KioskPins::new(vec![], sources())
			.unwrap_err()
			.to_string()
			.xpect_contains("0 build containers");
	}
}
