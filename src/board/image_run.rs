use crate::prelude::*;
use beet::prelude::*;

/// A host workflow script, driven by the pins its declaration holds: an
/// image's under `images/`, the kiosk APK's or the Pacman package's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageScript {
	/// `images/build.sh`, an image built rootless in the pinned container.
	Build,
	/// `images/vm.sh`, the image booted in QEMU to its readiness line, on
	/// the machine nearest the board.
	Vm,
	/// `images/test.sh`, the acceptance tests against a built image: its
	/// pins and audits, and its boot in QEMU.
	Test,
	/// `android/kiosk/build.sh`, the kiosk APK built and signed rootless in
	/// its pinned container.
	KioskApk,
	/// `arch/package.sh`, the Pacman package pinned, built or proved in its
	/// pinned container.
	PacmanPackage,
}

impl ImageScript {
	/// The script, relative to the repository.
	pub fn path(&self) -> &'static str {
		match self {
			Self::Build => "images/build.sh",
			Self::Vm => "images/vm.sh",
			Self::Test => "images/test.sh",
			Self::KioskApk => "android/kiosk/build.sh",
			Self::PacmanPackage => "arch/package.sh",
		}
	}
}

/// One run of an [`ImageScript`]: the script, its arguments and the
/// environment holding every pin, taken from its declaration alone, and a
/// secret it reads on stdin, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRun {
	script: ImageScript,
	args: Vec<SmolStr>,
	env: Vec<(SmolStr, SmolStr)>,
	input: Option<SecretValue>,
}

impl ImageRun {
	/// The run of `script` for `manifest`'s image, refusing an unpinned
	/// board.
	pub fn new(
		manifest: &BoardManifest,
		script: ImageScript,
		extra_args: impl IntoIterator<Item = SmolStr>,
	) -> Result<Self> {
		Self {
			script,
			args: [
				manifest.board().name.clone(),
				manifest.image().name.clone(),
			]
			.into_iter()
			.chain(extra_args)
			.collect(),
			env: manifest.image_env()?,
			input: None,
		}
		.xok()
	}

	/// The run of `script` with `env`, every pin already taken from its
	/// declaration.
	pub fn with_env(
		script: ImageScript,
		args: impl IntoIterator<Item = SmolStr>,
		env: Vec<(SmolStr, SmolStr)>,
	) -> Self {
		Self {
			script,
			args: args.into_iter().collect(),
			env,
			input: None,
		}
	}

	/// Writes `input` to the script's stdin, ie a key it must never find on
	/// disk or in its environment. A dry run never shows it.
	pub fn with_input(mut self, input: SecretValue) -> Self {
		self.input = Some(input);
		self
	}

	/// The run of `script` for `image`, or the base where none is named, of
	/// the board `entity` is authored under.
	pub async fn of(
		entity: &AsyncEntity,
		script: ImageScript,
		image: Option<&str>,
		extra_args: impl IntoIterator<Item = SmolStr>,
	) -> Result<Self> {
		Self::new(&BoardManifest::of(entity, image).await?, script, extra_args)
	}

	/// The command as one shell line run from the repository, its
	/// environment first.
	pub fn render(&self) -> String {
		self.env
			.iter()
			.map(|(key, value)| format!("{key}={}", shell_quote(value)))
			.chain(std::iter::once(self.script.path().to_string()))
			.chain(self.args.iter().map(|arg| shell_quote(arg)))
			.collect::<Vec<_>>()
			.join(" \\\n  ")
			.xmap(|line| format!("env {line}\n"))
	}

	/// Runs the script from the repository root sharing this terminal, its
	/// input on stdin, or with `dry_run` only renders it, refusing a non-zero
	/// exit.
	pub async fn dispatch(self, dry_run: bool) -> Result<String> {
		if dry_run {
			return self.render().xok();
		}
		let root = AbsPath::workspace_root();
		// absolute, since a relative program resolves against this process's
		// directory, not the child's
		let script = root.join(self.script.path());
		let process = ChildProcess::new(script.as_str())
			.with_args(self.args.iter().cloned())
			.with_envs(self.env.iter().cloned())
			.with_cwd(root);
		let status = match &self.input {
			None => process.spawn()?.status().await?,
			Some(input) => Self::run_with_input(process, input).await?,
		};
		if !status.success() {
			bevybail!(
				"`{}` exited with {}",
				self.script.path(),
				status
					.code()
					.map(|code| code.to_string())
					.unwrap_or_else(|| "a signal".into())
			);
		}
		format!("{} passed\n", self.script.path()).xok()
	}

	/// Runs `process` sharing this terminal but for its stdin, which carries
	/// `input` and then closes.
	async fn run_with_input(
		process: ChildProcess,
		input: &SecretValue,
	) -> Result<std::process::ExitStatus> {
		use beet::exports::futures_lite::AsyncWriteExt;
		let mut child = process
			.into_command_async()
			.stdin(std::process::Stdio::piped())
			.spawn()?;
		let mut stdin = child
			.stdin
			.take()
			.ok_or_else(|| bevyhow!("the script's stdin was not piped"))?;
		stdin.write_all(input.expose().as_bytes()).await?;
		// the script reads to EOF, so the pipe closes before the wait
		drop(stdin);
		child.status().await?.xok()
	}
}

/// `value` single quoted where a shell would split or expand it.
fn shell_quote(value: &str) -> String {
	let plain = !value.is_empty()
		&& value
			.chars()
			.all(|ch| ch.is_ascii_alphanumeric() || "@%+=:,./_-".contains(ch));
	if plain {
		value.to_string()
	} else {
		format!("'{}'", value.replace('\'', r"'\''"))
	}
}

/// Builds one of the board's images rootless in the pinned container, every
/// pin taken from the board's declaration: its sysroot first, then its
/// runtime against that and its package ([`ImagePackage`]), then the
/// image holding both. A board with an unpinned input is refused before
/// anything is fetched.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn BuildImage(
	/// Print the commands and their pinned environment without running them.
	#[param]
	dry_run: bool,
	/// The image built, defaults to `base`.
	#[param]
	image: Option<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let manifest = BoardManifest::of(&cx.caller, image.as_deref()).await?;
	let sysroot =
		ImageRun::new(&manifest, ImageScript::Build, ["sysroot".into()])?;
	let assemble =
		ImageRun::new(&manifest, ImageScript::Build, ["image".into()])?;
	let mut report = sysroot.dispatch(dry_run).await?;
	if let Some(package) = ImagePackage::of(&manifest)?
		&& !dry_run
	{
		report.push_str(&package.lay_out(&cx.world()).await?);
	}
	report.push_str(&assemble.dispatch(dry_run).await?);
	report.xok()
}

/// Boots one of the board's built images in QEMU with no network, exiting
/// zero on `BEET_READY` and a clean power off, or on `BEET_READY` and every
/// step passed.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn BootImage(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	/// Extra kernel command line arguments, ie `systemd.debug_shell=ttyAMA0`,
	/// a root shell on the board's own console.
	#[param]
	append: Option<String>,
	/// Seconds before giving up on a readiness line, defaults to 600.
	#[param]
	timeout: Option<u64>,
	/// The image booted, defaults to `base`.
	#[param]
	image: Option<SmolStr>,
	/// What to do once the guest is ready, in order, in place of powering it
	/// off, ie `screenshot:guest`, `type:ls`, `key:a` or `wait:<regex>`: `images/vm.py`.
	#[param]
	step: Vec<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let append = append.map(|append| ["--append".into(), append.into()]);
	let timeout =
		timeout.map(|secs| ["--timeout".into(), secs.to_string().into()]);
	let steps = step.into_iter().flat_map(|step| ["--step".into(), step]);
	ImageRun::of(
		&cx.caller,
		ImageScript::Vm,
		image.as_deref(),
		append.into_iter().chain(timeout).flatten().chain(steps),
	)
	.await?
	.dispatch(dry_run)
	.await
}

/// Runs the acceptance tests against one of the board's built images: refused
/// pins, inputs and undeclared additions, its readiness and recovery shell in
/// QEMU, and as its package, fragments and boot method ask a silent runtime,
/// its screen and input, a broken service, its board's audit or a reproducing
/// rebuild.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TestImage(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	/// The image tested, defaults to `base`.
	#[param]
	image: Option<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	ImageRun::of(&cx.caller, ImageScript::Test, image.as_deref(), [])
		.await?
		.dispatch(dry_run)
		.await
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::board::manifest::test::*;

	#[beet::test]
	fn dry_run_renders_the_pinned_command() {
		let manifest = virt(pinned_sources()).unwrap();
		ImageRun::new(&manifest, ImageScript::Vm, [
			"--append".into(),
			"a b".into(),
		])
		.unwrap()
		.render()
		.xpect_starts_with("env BEET_BOARD=virt \\\n")
		.xpect_contains("BUILDROOT_SHA256=74e99aa5")
		.xpect_contains("BEET_KERNEL_VERSION=6.12.117")
		.xpect_contains(
			"images/vm.sh \\\n  virt \\\n  base \\\n  --append \\\n  'a b'",
		);
	}

	#[beet::test]
	fn refuses_an_unbuildable_run() {
		for manifest in [
			virt(sources(BootMethod::QemuDirect)),
			manifest(BootMethod::RpiNetboot),
		] {
			ImageRun::new(&manifest.unwrap(), ImageScript::Build, [])
				.unwrap_err()
				.to_string()
				.xpect_contains("unpinned inputs");
		}
	}

	#[beet::test]
	fn quotes_only_what_a_shell_would_split() {
		shell_quote("sha256:ab/c-1.2").xpect_eq("sha256:ab/c-1.2");
		shell_quote("a b").xpect_eq("'a b'");
		shell_quote("it's").xpect_eq(r"'it'\''s'");
		shell_quote("").xpect_eq("''");
	}
}
