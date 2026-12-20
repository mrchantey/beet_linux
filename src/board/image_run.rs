use crate::prelude::*;
use beet::prelude::*;

/// A host workflow script, driven by the pins its declaration holds: a
/// board's under `images/`, or the kiosk APK's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageScript {
	/// `images/build.sh`, the board's image built rootless in the pinned
	/// container.
	Build,
	/// `images/vm.sh`, the image booted in QEMU with readiness markers.
	Vm,
	/// `images/test.sh`, the acceptance tests against a built image: its
	/// pins and audits, and for a QEMU board its boot.
	Test,
	/// `android/kiosk/build.sh`, the kiosk APK built and signed rootless in
	/// its pinned container.
	KioskApk,
}

impl ImageScript {
	/// The script, relative to the repository.
	pub fn path(&self) -> &'static str {
		match self {
			Self::Build => "images/build.sh",
			Self::Vm => "images/vm.sh",
			Self::Test => "images/test.sh",
			Self::KioskApk => "android/kiosk/build.sh",
		}
	}

	/// Refuses booting an image the board's boot method cannot run in QEMU.
	fn check(&self, board: &Board) -> Result<()> {
		if *self == Self::Vm && board.boot != BootMethod::QemuDirect {
			bevybail!(
				"board `{}` boots by {:?}, which `{}` cannot boot",
				board.name,
				board.boot,
				self.path()
			);
		}
		Ok(())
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
	/// The run of `script` for `manifest`'s board, refusing an unpinned
	/// board or a script its boot method cannot run.
	pub fn new(
		manifest: &BoardManifest,
		script: ImageScript,
		extra_args: impl IntoIterator<Item = SmolStr>,
	) -> Result<Self> {
		script.check(manifest.board())?;
		Self {
			script,
			args: std::iter::once(manifest.board().name.clone())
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

	/// The run of `script` for the board `entity` is authored under.
	pub async fn of(
		entity: &AsyncEntity,
		script: ImageScript,
		extra_args: impl IntoIterator<Item = SmolStr>,
	) -> Result<Self> {
		Self::new(&BoardManifest::of(entity).await?, script, extra_args)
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

/// Builds the board's image rootless in the pinned container, every pin
/// taken from the board's declaration. A board with an unpinned input is
/// refused before anything is fetched.
#[action(route = "build")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn BuildImage(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	ImageRun::of(&cx.caller, ImageScript::Build, [])
		.await?
		.dispatch(dry_run)
		.await
}

/// Boots the board's built image in QEMU with no network, exiting zero on
/// `BEET_READY` and a clean power off.
#[action(route = "vm")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn BootImage(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	/// Extra kernel command line arguments, ie `systemd.debug_shell`.
	#[param]
	append: Option<String>,
	/// Seconds before giving up on a readiness marker, defaults to 600.
	#[param]
	timeout: Option<u64>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let append = append.map(|append| ["--append".into(), append.into()]);
	let timeout =
		timeout.map(|secs| ["--timeout".into(), secs.to_string().into()]);
	ImageRun::of(
		&cx.caller,
		ImageScript::Vm,
		append.into_iter().chain(timeout).flatten(),
	)
	.await?
	.dispatch(dry_run)
	.await
}

/// Runs the acceptance tests against the board's built image: refused pins
/// and inputs, then for a QEMU board readiness, a broken service, a missing
/// marker and an unchanged base, and for a maskrom board the audit's
/// refusals, the recorded output hashes and a reproducing rebuild.
#[action(route = "test")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TestImage(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	ImageRun::of(&cx.caller, ImageScript::Test, [])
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
		.xpect_contains("images/vm.sh \\\n  virt \\\n  --append \\\n  'a b'");
	}

	#[beet::test]
	fn refuses_an_unbuildable_run() {
		// a maskrom board cannot boot in QEMU, whatever its pins
		ImageRun::new(
			&manifest(BootMethod::RockchipMaskrom).unwrap(),
			ImageScript::Vm,
			[],
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("cannot boot");
		ImageRun::new(
			&virt(sources(BootMethod::QemuDirect)).unwrap(),
			ImageScript::Build,
			[],
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("unpinned inputs");
	}

	#[beet::test]
	fn quotes_only_what_a_shell_would_split() {
		shell_quote("sha256:ab/c-1.2").xpect_eq("sha256:ab/c-1.2");
		shell_quote("a b").xpect_eq("'a b'");
		shell_quote("it's").xpect_eq(r"'it'\''s'");
		shell_quote("").xpect_eq("''");
	}
}
