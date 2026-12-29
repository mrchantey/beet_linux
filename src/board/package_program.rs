use beet::prelude::*;

/// A program a document of a package opens for a person, ie in a pane of its
/// workspace, as one line of its image's inventory, which `images/audit.sh`
/// holds to what the image's layers declare.
///
/// ```
/// # use beet_linux::prelude::*;
/// # use beet::prelude::*;
/// PackageProgram::new("foot", ["--title", "a shell"])
/// 	.to_string()
/// 	.xpect_eq("foot --title \"a shell\"");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PackageProgram {
	/// The program.
	command: SmolStr,
	/// What it is given.
	args: Vec<SmolStr>,
}

/// The program, then each argument, quoted where it would not read as one.
impl core::fmt::Display for PackageProgram {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.command)?;
		for arg in &self.args {
			match arg.is_empty() || arg.contains(char::is_whitespace) {
				true => write!(f, " {arg:?}")?,
				false => write!(f, " {arg}")?,
			}
		}
		Ok(())
	}
}

impl PackageProgram {
	/// A program its launcher names nowhere a document says, ie a `<Shell/>`,
	/// which runs whatever shell its account has.
	pub const UNNAMED: &'static str = "unnamed";
	/// Every application installed, which a `<DesktopEntries/>` opens.
	pub const INSTALLED: &'static str = "*.desktop";

	/// `command` given `args`.
	pub fn new(
		command: impl Into<SmolStr>,
		args: impl IntoIterator<Item: Into<SmolStr>>,
	) -> Self {
		Self {
			command: command.into(),
			args: args.into_iter().map(Into::into).collect(),
		}
	}

	/// Each one `body` opens, however its document wrote the launcher: as a
	/// tag or a spread, in any format beet reads.
	pub fn in_body(body: &SceneBody) -> impl Iterator<Item = Self> + '_ {
		body.entities
			.values()
			.flat_map(|entity| entity.iter())
			.filter_map(|(key, launcher)| {
				match EntityBody::type_label(key).as_str() {
					"Shell" | "WaylandLauncher" => {
						Self::of_launcher(launcher).xsome()
					}
					"DesktopEntries" => {
						Self::new(Self::INSTALLED, None::<SmolStr>).xsome()
					}
					_ => None,
				}
			})
	}

	/// The one a launcher's props name, an argument bound to a value rather
	/// than written being [`UNNAMED`](Self::UNNAMED) as a program is.
	fn of_launcher(props: &Value) -> Self {
		let named = |value: &Value| {
			value.as_str().unwrap_or(Self::UNNAMED).xmap(SmolStr::from)
		};
		let prop = |name: &str| props.as_map().ok()?.get(name).ok();
		Self {
			command: prop("command")
				.map_or(Self::UNNAMED.into(), |command| named(command)),
			args: match prop("args") {
				Some(Value::List(args)) => args.iter().map(named).collect(),
				Some(_) => vec![Self::UNNAMED.into()],
				None => default(),
			},
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A launcher the world reading a document has, beside those it lacks.
	#[template]
	fn Shell(
		#[prop(default)] command: Option<SmolStr>,
		#[prop(default)] page: Option<SmolStr>,
	) -> impl Bundle {
		let _ = (command, page);
	}

	/// Each program `text`, a document at `path`, opens, the same whether or
	/// not the world reading it has the launcher.
	fn programs(path: &str, text: &str) -> Vec<String> {
		let world = |plugin: fn(&mut App)| {
			App::new()
				.add_plugins((AsyncPlugin, ScenePlugin, plugin))
				.world_mut()
				.xmap(core::mem::take)
		};
		let lacking = programs_in(&world(|_| {}), path, text);
		programs_in(
			&world(|app| {
				app.install_types::<Shell>();
			}),
			path,
			text,
		)
		.xpect_eq(lacking.clone());
		lacking
	}

	fn programs_in(world: &World, path: &str, text: &str) -> Vec<String> {
		let body = DocParsers::of(world)
			.body(&MediaBytes::new(
				MediaType::from_path(path),
				text.to_string(),
			))
			.unwrap();
		PackageProgram::in_body(&body)
			.map(|program| program.to_string())
			.collect()
	}

	#[beet::test]
	fn finds_a_launcher_however_it_is_written() {
		let bash = vec!["/usr/bin/bash".to_string()];
		programs(
			"main.bsx",
			"<Shell\n\tpage=\"/a>b\"\n\tcommand=\"/usr/bin/bash\"/>",
		)
		.xpect_eq(bash.clone());
		// spread on the entity it is most, alone and among others
		programs(
			"main.bsx",
			r#"<Route path="shell" {Shell{command:"/usr/bin/bash"}}/>"#,
		)
		.xpect_eq(bash.clone());
		programs(
			"main.bsx",
			r#"<div><Route path="shell" {(RequestLogger, Shell{command:"/usr/bin/bash"})}/></div>"#,
		)
		.xpect_eq(bash.clone());
		// in a page that is not all markup
		for path in ["routes/page.mdx", "routes/page.md"] {
			programs(
				path,
				"# A page\n\n<Shell command=\"/usr/bin/bash\"/>\n\nand *more*",
			)
			.xpect_eq(bash.clone());
		}
	}

	#[beet::test]
	fn names_what_each_launcher_runs() {
		// a program is no more than its arguments make it
		programs(
			"main.bsx",
			r#"<WaylandLauncher command="foot" args=["--config=/dev/null", "/usr/bin/bash"]/>"#,
		)
		.xpect_eq(vec!["foot --config=/dev/null /usr/bin/bash".to_string()]);
		programs("main.bsx", r#"<DesktopEntries page="/window"/>"#)
			.xpect_eq(vec!["*.desktop".to_string()]);
		// the account's own
		programs("main.bsx", r#"<Route path="shell"><Shell/></Route>"#)
			.xpect_eq(vec!["unnamed".to_string()]);
		// one a value names, which a world with the launcher does not read
		programs_in(
			&<(AsyncPlugin, ScenePlugin)>::world(),
			"main.bsx",
			r#"<p><Shell command=$prop:command/></p>"#,
		)
		.xpect_eq(vec!["unnamed".to_string()]);
	}

	#[beet::test]
	fn passes_what_only_speaks_of_one() {
		programs(
			"main.bsx",
			r#"<!-- as `<Shell command="/usr/bin/bash"/>` would --><p label="Shell">Shell</p>"#,
		)
		.xpect_empty();
		programs("page.md", "as `<Shell/>` would\n\n```bsx\n<Shell/>\n```\n")
			.xpect_empty();
	}

	/// Each image that opens a program has it declared by its own fragments,
	/// said here as its build would refuse it, for a change to either.
	#[beet::test]
	fn images_open_what_their_fragments_declare() {
		let images = AbsPath::workspace_root().join("images");
		let lines = |text: &str| {
			text.lines()
				.filter_map(|line| line.strip_prefix("program "))
				.map(str::to_string)
				.collect::<Vec<_>>()
		};
		for (package, fragments) in [
			("terminal", vec!["terminal"]),
			("shell", vec!["terminal", "shell"]),
			("wayland", vec!["wayland"]),
		] {
			let entry = images.join("packages").join(package).join("main.bsx");
			let mut opened =
				programs("main.bsx", &fs_ext::read_to_string(entry).unwrap());
			let mut declared = fragments
				.into_iter()
				.map(|fragment| {
					images
						.join("fragments")
						.join(fragment)
						.join("additions.txt")
				})
				.flat_map(|file| lines(&fs_ext::read_to_string(file).unwrap()))
				.collect::<Vec<_>>();
			opened.sort();
			declared.sort();
			opened.xpect_eq(declared);
		}
	}
}
