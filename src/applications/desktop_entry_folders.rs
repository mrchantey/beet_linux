//! [`DesktopEntryFolders`], where a machine and its person keep their desktop
//! entries.
use super::*;
use beet::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// The folders a person's desktop entries are in, theirs before the system's:
/// an entry of an earlier folder stands for any of its id in a later one.
#[derive(Debug, Default, Clone)]
pub struct DesktopEntryFolders(Vec<PathBuf>);

impl DesktopEntryFolders {
	/// The folder of each data folder that holds its entries.
	const NAME: &'static str = "applications";
	const EXTENSION: &'static str = "desktop";
	/// The system's data folders where nothing names them.
	const DATA_DIRS: &'static str = "/usr/local/share:/usr/share";

	/// Those of whoever this process runs as, by the
	/// [XDG Base Directory Specification](https://specifications.freedesktop.org/basedir-spec/0.8/).
	pub fn of_process() -> Self {
		let system = env_ext::var("XDG_DATA_DIRS")
			.ok()
			.filter(|folders| !folders.is_empty())
			.unwrap_or(Self::DATA_DIRS.into());
		fs_ext::data_dir()
			.ok()
			.into_iter()
			.chain(std::env::split_paths(system.as_str()))
			// a relative one is no folder of theirs, by the specification
			.filter(|folder| folder.is_absolute())
			.map(|folder| folder.join(Self::NAME))
			.xmap(Self::new)
	}

	/// These `folders` of desktop entries, the first deciding.
	pub fn new(folders: impl IntoIterator<Item = PathBuf>) -> Self {
		Self(folders.into_iter().collect())
	}

	/// The folders there are now, any other holding nothing yet.
	pub fn existing(&self) -> impl Iterator<Item = &Path> {
		self.0
			.iter()
			.map(PathBuf::as_path)
			.filter(|folder| folder.is_dir())
	}

	/// Each entry `reader` offers, by name. One that cannot be read is left
	/// out, and said.
	pub fn read(&self, reader: &DesktopEntryReader) -> Vec<DesktopEntry> {
		let mut seen = HashSet::<SmolStr>::default();
		let mut entries = Vec::new();
		for folder in self.existing() {
			let files =
				ReadDir::files_recursive(folder).unwrap_or_else(|err| {
					warn!(
						"the desktop entries of {folder:?} are not read: {err}"
					);
					default()
				});
			for file in files {
				let Some(id) = Self::id(folder, &file) else {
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
		entries.sort_by_cached_key(|entry| {
			(entry.name.to_lowercase(), entry.id.clone())
		});
		entries
	}

	/// What names the entry `file` of `folder`, each folder on its way there
	/// ended by a dash, `None` for a file that is no desktop entry.
	fn id(folder: &Path, file: &Path) -> Option<SmolStr> {
		if file.extension()? != Self::EXTENSION {
			return None;
		}
		file.strip_prefix(folder)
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
		let folder = TempDir::new().unwrap();
		let [own, system, missing] = ["own", "system", "missing"]
			.map(|name| PathBuf::from(folder.join(name)));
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
			fs_ext::write(folder.join(path), text).unwrap();
		}
		DesktopEntryFolders::new([own, missing, system])
			.read(&default())
			.into_iter()
			.map(|entry| (entry.id, entry.name))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("radio".into(), "aerial".into()),
				("kde-kate".into(), "Kate".into()),
				("zebra".into(), "Zebra".into()),
			]);
	}
}
