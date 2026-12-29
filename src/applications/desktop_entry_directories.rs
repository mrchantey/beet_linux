//! [`DesktopEntryDirectories`], where a machine and its person keep their desktop
//! entries.
use super::*;
use beet::prelude::*;
use std::path::Path;

/// The directories a person's desktop entries are in, theirs before the
/// system's: an entry of an earlier one stands for any of its id in a later.
#[derive(Debug, Default, Clone, Deref)]
pub struct DesktopEntryDirectories(Vec<AbsPath>);

impl DesktopEntryDirectories {
	/// The directory of each data directory that holds its entries.
	const NAME: &'static str = "applications";
	const EXTENSION: &'static str = "desktop";
	/// The system's data directories where nothing names them.
	const DATA_DIRS: &'static str = "/usr/local/share:/usr/share";

	/// Those of whoever this process runs as, by the
	/// [XDG Base Directory Specification](https://specifications.freedesktop.org/basedir-spec/0.8/).
	pub fn of_process() -> Self {
		let system = env_ext::var("XDG_DATA_DIRS")
			.ok()
			.filter(|directories| !directories.is_empty())
			.unwrap_or(Self::DATA_DIRS.into());
		fs_ext::data_dir()
			.ok()
			.into_iter()
			.chain(std::env::split_paths(system.as_str()))
			// a relative one is none of theirs, by the specification
			.filter(|directory| directory.is_absolute())
			.filter_map(|directory| {
				AbsPath::new(directory.join(Self::NAME)).ok()
			})
			.xmap(Self::new)
	}

	/// These `directories` of desktop entries, the first deciding.
	pub fn new(directories: impl IntoIterator<Item = AbsPath>) -> Self {
		Self(directories.into_iter().collect())
	}

	/// Each entry `reader` offers, in the order of their ids. One that cannot
	/// be read is left out, and said, and a directory not there holds none.
	pub fn read(&self, reader: &DesktopEntryReader) -> Vec<DesktopEntry> {
		let mut seen = HashSet::<SmolStr>::default();
		let mut entries = Vec::new();
		for directory in
			self.iter().filter(|directory| fs_ext::is_dir(directory))
		{
			let files =
				ReadDir::files_recursive(directory).unwrap_or_else(|err| {
					warn!(
						"the desktop entries of {directory} are not read: {err}"
					);
					default()
				});
			for file in files {
				let Some(id) = Self::id(directory, &file) else {
					continue;
				};
				// whatever the first of an id says, no other of it is read
				if !seen.insert(id.clone()) {
					continue;
				}
				let entry = fs_ext::read_to_string(&file)
					.map_err(BevyError::from)
					.and_then(|text| {
						reader.read(&id, &file.to_string_lossy(), &text)
					});
				match entry {
					Ok(entry) => entries.extend(entry),
					Err(err) => {
						warn!("the desktop entry {file:?} is left out: {err}")
					}
				}
			}
		}
		entries.sort_by_cached_key(|entry| entry.id.clone());
		entries
	}

	/// What names the entry `file` of `parent`, each directory on its way there
	/// ended by a dash, `None` for a file that is no desktop entry.
	fn id(parent: &AbsPath, file: impl AsRef<Path>) -> Option<SmolStr> {
		let file = file.as_ref();
		if file.extension()? != Self::EXTENSION {
			return None;
		}
		file.strip_prefix(parent)
			.ok()?
			.with_extension("")
			.to_str()?
			.replace('/', "-")
			.xmap(SmolStr::from)
			.xsome()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// An entry named `name`, its other lines `lines`.
	fn entry(name: &str, lines: &str) -> String {
		format!(
			"[Desktop Entry]\nType=Application\nName={name}\nExec=run\n{lines}\n"
		)
	}

	#[beet::test]
	fn a_persons_own_entry_stands_for_the_systems() {
		let parent = TempDir::new().unwrap();
		let [own, system, missing] =
			["own", "system", "missing"].map(|name| parent.path().join(name));
		for (path, text) in [
			("system/zebra.desktop", entry("Zebra", "")),
			("system/kde/kate.desktop", entry("Kate", "")),
			("system/radio.desktop", entry("Radio", "")),
			("system/clock.desktop", entry("Clock", "")),
			("system/broken.desktop", "nothing".into()),
			("system/mimeinfo.cache", "[MIME Cache]".into()),
			// one changed, one put away
			("own/radio.desktop", entry("aerial", "")),
			("own/clock.desktop", entry("Clock", "Hidden=true")),
		] {
			fs_ext::write(parent.join(path), text).unwrap();
		}
		DesktopEntryDirectories::new([own, missing, system])
			.read(&default())
			.into_iter()
			.map(|entry| (entry.id, entry.name))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("kde-kate".into(), "Kate".into()),
				("radio".into(), "aerial".into()),
				("zebra".into(), "Zebra".into()),
			]);
	}
}
