//! [`DesktopEntry`], one application as its package describes it.
use beet::prelude::*;

/// An application a person may open, on the route of its own that opens it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct DesktopEntry {
	/// What names it, its file's path in the folder it was read from, ie
	/// `firefox` or `org.kde.kate`.
	pub id: SmolStr,
	/// What the person reads, in their language where the entry has it.
	pub name: SmolStr,
	/// The program.
	pub command: SmolStr,
	/// What it is given.
	pub args: Vec<SmolStr>,
	/// Where it starts, the person's home unless said.
	pub cwd: Option<SmolStr>,
	/// Whether it is worked in a terminal, having no window of its own.
	pub terminal: bool,
}

/// What an entry is read for: whose language, on which desktop, and where their
/// programs are.
#[derive(Debug, Default, Clone)]
pub struct DesktopEntryReader {
	/// The locales a value is taken in, the best first, ie `pt_BR` then `pt`.
	pub locales: Vec<SmolStr>,
	/// What this desktop is called, ie `Beet`.
	pub desktops: Vec<SmolStr>,
	/// The folders a program named by no path is found in.
	pub programs: Vec<std::path::PathBuf>,
}

/// The first group of a desktop entry, `[Desktop Entry]`.
struct EntryGroup<'a>(HashMap<&'a str, &'a str>);

impl DesktopEntryReader {
	/// The reader for whoever this process runs as.
	pub fn of_process() -> Self {
		let var = |key: &str| {
			env_ext::var(key).ok().filter(|value| !value.is_empty())
		};
		let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
			.into_iter()
			.find_map(var)
			.unwrap_or_default();
		Self {
			locales: Self::locales(&locale),
			desktops: var("XDG_CURRENT_DESKTOP")
				.unwrap_or_default()
				.split(':')
				.filter(|desktop| !desktop.is_empty())
				.map(SmolStr::from)
				.collect(),
			programs: std::env::split_paths(
				var("PATH").unwrap_or_default().as_str(),
			)
			.collect(),
		}
	}

	/// The locales a value is taken in for the person's `locale`, ie
	/// `sr_YU.UTF-8@Latn`, which names none where it is `C`.
	fn locales(locale: &str) -> Vec<SmolStr> {
		let (rest, modifier) = match locale.split_once('@') {
			Some((rest, modifier)) => (rest, Some(modifier)),
			None => (locale, None),
		};
		let rest = rest.split('.').next().unwrap_or_default();
		let (language, country) = match rest.split_once('_') {
			Some((language, country)) => (language, Some(country)),
			None => (rest, None),
		};
		if matches!(language, "" | "C" | "POSIX") {
			return default();
		}
		[
			(country, modifier),
			(country, None),
			(None, modifier),
			(None, None),
		]
		.into_iter()
		.map(|(country, modifier)| {
			let country =
				country.map(|name| format!("_{name}")).unwrap_or_default();
			let modifier =
				modifier.map(|name| format!("@{name}")).unwrap_or_default();
			SmolStr::from(format!("{language}{country}{modifier}"))
		})
		.collect::<Vec<_>>()
		.xtap(|locales| locales.dedup())
	}

	/// Reads `text`, the entry `id` whose file is at `file`, `None` for one
	/// this desktop does not offer: deleted by the person, meant for a menu of
	/// no kind or for another desktop, its program not installed, or no
	/// application at all.
	///
	/// ## Errors
	/// Errors where it is no desktop entry or its command is not one.
	pub fn read(
		&self,
		id: &str,
		file: &str,
		text: &str,
	) -> Result<Option<DesktopEntry>> {
		let group = EntryGroup::parse(text)?;
		if group.string("Type")?.as_deref() != Some("Application")
			|| group.is_true("Hidden")
			|| group.is_true("NoDisplay")
			|| !self.is_shown_here(&group)?
		{
			return None.xok();
		}
		if let Some(program) = group.string("TryExec")?
			&& !self.has_program(&program)
		{
			return None.xok();
		}
		let Some(exec) = group.string("Exec")? else {
			return None.xok();
		};
		let name = self
			.locales
			.iter()
			.find_map(|locale| {
				group.string(&format!("Name[{locale}]")).transpose()
			})
			.or_else(|| group.string("Name").transpose())
			.transpose()?
			.ok_or_else(|| bevyhow!("it has no `Name`"))?;
		let icon = group.string("Icon")?;
		let mut args =
			DesktopEntry::arguments(&exec, &name, icon.as_deref(), file)?
				.into_iter();
		DesktopEntry {
			id: id.into(),
			command: args
				.next()
				.ok_or_else(|| bevyhow!("its `Exec` names no program"))?,
			args: args.collect(),
			cwd: group.string("Path")?.filter(|path| !path.is_empty()),
			terminal: group.is_true("Terminal"),
			name,
		}
		.xsome()
		.xok()
	}

	/// Whether `group` is meant for this desktop, the first of its names that
	/// either list holds deciding.
	fn is_shown_here(&self, group: &EntryGroup) -> Result<bool> {
		let only = group.list("OnlyShowIn")?;
		let not = group.list("NotShowIn")?;
		for desktop in &self.desktops {
			if only.iter().flatten().any(|name| name == desktop) {
				return true.xok();
			}
			if not.iter().flatten().any(|name| name == desktop) {
				return false.xok();
			}
		}
		only.is_none().xok()
	}

	/// Whether `program`, a path or a name, is one that may be run.
	fn has_program(&self, program: &str) -> bool {
		use std::os::unix::fs::PermissionsExt;
		let runs = |path: std::path::PathBuf| {
			path.metadata().is_ok_and(|data| {
				data.is_file() && data.permissions().mode() & 0o111 != 0
			})
		};
		match program.contains('/') {
			true => runs(program.into()),
			false => self
				.programs
				.iter()
				.any(|folder| runs(folder.join(program))),
		}
	}
}

impl DesktopEntry {
	/// The arguments `exec` gives, each as it is with nothing expanded in it,
	/// its field codes standing for the entry's own `name`, `icon` and `file`
	/// and for no file or url to open.
	///
	/// ## Errors
	/// Errors where a quote is left open and at a field code there is none of.
	fn arguments(
		exec: &str,
		name: &str,
		icon: Option<&str>,
		file: &str,
	) -> Result<Vec<SmolStr>> {
		let mut args = Vec::<SmolStr>::new();
		let mut chars = exec.chars().peekable();
		loop {
			while chars.next_if(char::is_ascii_whitespace).is_some() {}
			if chars.peek().is_none() {
				return args.xok();
			}
			let mut arg = String::new();
			// an argument quoted is one though it is empty, and one that was
			// only a code for nothing is none
			let mut is_quoted = false;
			while let Some(ch) = chars.next_if(|ch| !ch.is_ascii_whitespace()) {
				match ch {
					'"' => {
						is_quoted = true;
						Self::read_quoted(&mut chars, &mut arg)?;
					}
					'%' => match chars.next() {
						Some('%') => arg.push('%'),
						Some('c') => arg.push_str(name),
						Some('k') => arg.push_str(file),
						Some('i') => {
							if let Some(icon) = icon {
								args.push("--icon".into());
								arg.push_str(icon);
							}
						}
						// a file or url, and those the specification retired
						Some(
							'f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'v'
							| 'm',
						) => {}
						Some(code) => {
							bevybail!(
								"its `Exec` has the unknown code `%{code}`"
							)
						}
						None => bevybail!("its `Exec` ends in a lone `%`"),
					},
					ch => arg.push(ch),
				}
			}
			if is_quoted || !arg.is_empty() {
				args.push(arg.into());
			}
		}
	}

	/// Reads up to the quote closing the one just read into `arg`.
	fn read_quoted(
		chars: &mut impl Iterator<Item = char>,
		arg: &mut String,
	) -> Result {
		loop {
			match chars.next() {
				Some('"') => return OK,
				Some('\\') => match chars.next() {
					Some(ch @ ('"' | '`' | '$' | '\\')) => arg.push(ch),
					Some(ch) => arg.extend(['\\', ch]),
					None => break,
				},
				Some(ch) => arg.push(ch),
				None => break,
			}
		}
		bevybail!("its `Exec` leaves a quote open")
	}
}

impl<'a> EntryGroup<'a> {
	const HEADER: &'static str = "[Desktop Entry]";

	fn parse(text: &'a str) -> Result<Self> {
		let mut lines = text
			.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty() && !line.starts_with('#'));
		if lines.next() != Some(Self::HEADER) {
			bevybail!("it does not begin with `{}`", Self::HEADER);
		}
		lines
			.take_while(|line| !line.starts_with('['))
			.filter_map(|line| line.split_once('='))
			.map(|(key, value)| (key.trim_end(), value.trim_start()))
			.collect::<HashMap<_, _>>()
			.xmap(Self)
			.xok()
	}

	fn is_true(&self, key: &str) -> bool {
		self.0.get(key).is_some_and(|value| *value == "true")
	}

	/// The text at `key`, each escape in it read.
	fn string(&self, key: &str) -> Result<Option<SmolStr>> {
		self.0
			.get(key)
			.map(|value| Self::unescape(key, value, None))
			.transpose()?
			.and_then(|parts| parts.into_iter().next())
			.xok()
	}

	/// The list at `key`, a semicolon after each.
	fn list(&self, key: &str) -> Result<Option<Vec<SmolStr>>> {
		self.0
			.get(key)
			.map(|value| Self::unescape(key, value, Some(';')))
			.transpose()
	}

	/// `value` with each escape read, split at each `separator` that is not
	/// one, the text after the last left out where it is empty.
	fn unescape(
		key: &str,
		value: &str,
		separator: Option<char>,
	) -> Result<Vec<SmolStr>> {
		let mut parts = Vec::new();
		let mut part = String::new();
		let mut chars = value.chars();
		while let Some(ch) = chars.next() {
			match ch {
				'\\' => match chars.next() {
					Some('s') => part.push(' '),
					Some('n') => part.push('\n'),
					Some('t') => part.push('\t'),
					Some('r') => part.push('\r'),
					Some('\\') => part.push('\\'),
					Some(ch) if Some(ch) == separator => part.push(ch),
					_ => {
						bevybail!("its `{key}` has an escape there is none of")
					}
				},
				ch if Some(ch) == separator => {
					parts.push(core::mem::take(&mut part).into())
				}
				ch => part.push(ch),
			}
		}
		if separator.is_none() || !part.is_empty() {
			parts.push(part.into());
		}
		parts.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn reader() -> DesktopEntryReader {
		DesktopEntryReader {
			desktops: vec!["Beet".into()],
			..default()
		}
	}

	fn read(lines: &str) -> Result<Option<DesktopEntry>> {
		reader().read(
			"radio",
			"/usr/share/applications/radio.desktop",
			&format!(
				"# a comment\n\n[Desktop Entry]\nType=Application\nName=Radio\n{lines}\n\n[Desktop Action new]\nExec=other\n"
			),
		)
	}

	fn arguments(exec: &str) -> Vec<SmolStr> {
		let entry = read(&format!("Icon=dial\nExec={exec}")).unwrap().unwrap();
		[vec![entry.command], entry.args].concat()
	}

	#[beet::test]
	fn an_argument_is_never_expanded() {
		arguments(r#"radio --tune %U"#).xpect_eq(vec!["radio", "--tune"]);
		arguments(r#"/opt/my\sradio/bin/radio $HOME ~ *; rm -rf"#).xpect_eq(
			vec![
				"/opt/my",
				"radio/bin/radio",
				"$HOME",
				"~",
				"*;",
				"rm",
				"-rf",
			],
		);
		// the value's own escapes are read, then those of a quoted argument
		arguments(r#""/opt/my radio" "a \\"b\\" \\$c \\\\ %" "" x"y z""#)
			.xpect_eq(vec!["/opt/my radio", r#"a "b" $c \ %"#, "", "xy z"]);
	}

	#[beet::test]
	fn a_field_code_is_the_entrys_own() {
		arguments("radio %i --title=%c %k 100%% %f %d").xpect_eq(vec![
			"radio",
			"--icon",
			"dial",
			"--title=Radio",
			"/usr/share/applications/radio.desktop",
			"100%",
		]);
		for (exec, fault) in [
			("radio %q", "unknown code `%q`"),
			("radio %", "lone `%`"),
			("radio \"now", "a quote open"),
			("%f", "names no program"),
			(r"radio \x", "an escape"),
		] {
			read(&format!("Exec={exec}"))
				.unwrap_err()
				.to_string()
				.xpect_contains(fault);
		}
	}

	#[beet::test]
	fn offers_what_this_desktop_should() {
		let offers =
			|lines: &str| read(&format!("Exec=radio\n{lines}")).unwrap();
		for shown in [
			"",
			"OnlyShowIn=GNOME;Beet;",
			"NotShowIn=GNOME;",
			"NoDisplay=false",
			"TryExec=/bin/sh",
		] {
			offers(shown).xpect_some();
		}
		for hidden in [
			"OnlyShowIn=GNOME;",
			"NotShowIn=KDE;Beet",
			"NoDisplay=true",
			"Hidden=true",
			"TryExec=radio-is-not-installed",
			"TryExec=/etc/passwd",
		] {
			offers(hidden).xpect_none();
		}
		// one started over the bus alone has no command to run
		read("DBusActivatable=true").unwrap().xpect_none();
		reader()
			.read("site", "", "[Desktop Entry]\nType=Link\nName=Site\n")
			.unwrap()
			.xpect_none();
		reader()
			.read("text", "", "not an entry")
			.unwrap_err()
			.to_string()
			.xpect_contains("does not begin");
	}

	#[beet::test]
	fn is_named_in_the_persons_language() {
		DesktopEntryReader::locales("sr_YU.UTF-8@Latn").xpect_eq(vec![
			"sr_YU@Latn",
			"sr_YU",
			"sr@Latn",
			"sr",
		]);
		DesktopEntryReader::locales("de").xpect_eq(vec!["de"]);
		DesktopEntryReader::locales("C.UTF-8")
			.is_empty()
			.xpect_true();
		const NAMES: &str = "[Desktop Entry]\nType=Application\nName=Radio\nName[pt]=Rádio\nName[pt_BR]=Rádio do Brasil\nExec=radio\n";
		for (locale, name) in [
			("pt_BR.UTF-8", "Rádio do Brasil"),
			("pt_PT.UTF-8", "Rádio"),
			("de_DE.UTF-8", "Radio"),
		] {
			DesktopEntryReader {
				locales: DesktopEntryReader::locales(locale),
				..reader()
			}
			.read("radio", "", NAMES)
			.unwrap()
			.unwrap()
			.name
			.xpect_eq(name);
		}
	}
}
