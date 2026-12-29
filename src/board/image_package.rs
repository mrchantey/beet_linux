use crate::prelude::*;
use beet::prelude::*;
use std::collections::BTreeSet;

/// An image's package and the runtime it declares, laid out as they lie in
/// the image: the package at [`PACKAGE`](Self::PACKAGE) and its runtime at
/// [`RUNTIME`](Self::RUNTIME), under `package/` in the image's build
/// directory, which `images/build.sh` copies over every layer's overlay.
///
/// A path dependency is found by where it lies from the package naming it, so
/// each lies in [`SOURCES`](Self::SOURCES) as it does here, beneath the
/// deepest folder holding them all, and [`PACKAGE`](Self::PACKAGE) is a link
/// to the image's own. Its runtime runs from the folder the link names, a
/// path through the link itself reaching none of the others.
#[derive(Debug, Clone)]
pub struct ImagePackage {
	/// The package's folder in this repository.
	source: AbsPath,
	/// The layout's root.
	root: AbsPath,
	/// The board's platform, which the runtime is built for.
	platform: Platform,
	/// The image's own C libraries and headers, which the runtime links.
	sysroot: AbsPath,
	/// This repository, whose own binary the runtime is a build of.
	repository: AbsPath,
}

impl ImagePackage {
	/// Where an image finds its package, which its runtime compiles in
	/// memory as it boots, the root being read only.
	pub const PACKAGE: &'static str = "usr/share/beet/package";
	/// Where an image keeps its package and every path dependency.
	pub const SOURCES: &'static str = "usr/share/beet/sources";
	/// Where an image keeps its runtime.
	pub const RUNTIME: &'static str = "usr/bin/beet";
	/// Each [`PackageProgram`] the package opens, one a line, beside the
	/// layout, where `images/audit.sh` reads them.
	pub const PROGRAMS: &'static str = "programs.txt";

	/// The package of `manifest`'s image, `None` for an image without one.
	pub fn of(manifest: &BoardManifest) -> Result<Option<Self>> {
		let Some(package) = &manifest.image().package else {
			return Ok(None);
		};
		let build = manifest.build_dir()?.into_abs();
		let repository = AbsPath::workspace_root();
		Self {
			source: AbsPath::new(repository.join(package.as_str()))?,
			root: build.join("package"),
			platform: manifest.board().platform,
			sysroot: build.join("staging"),
			repository,
		}
		.xsome()
		.xok()
	}

	/// Lays the package and its runtime out, clearing what an earlier build
	/// laid out: the package's files and each path dependency's, as a compile
	/// lists them, with the runtimes its pages run in a browser, and the one
	/// runtime it declares for the board's platform, built against the
	/// image's sysroot. A package that does not compile from those files
	/// alone is refused, since the image holds no other.
	pub async fn lay_out(&self, world: &AsyncWorld) -> Result<String> {
		// 1. the packages' files and the pages' runtimes, and those alone
		let runtime = self.lay_out_package(world).await?;
		// 2. the runtime, built elsewhere so it never becomes a package file
		let build = self.root.join("../runtime");
		RuntimeBuild::default()
			.with_cargo_package("beet_linux")
			.with_bin("beet-linux")
			.with_workspace_dir(self.repository.clone())
			.with_sysroot(self.sysroot.clone())
			.build(&build, &ExportRuntimes(vec![runtime.clone()]))
			.await?;
		let runtime = build.join(runtime.files()[0].as_str());
		fs_ext::copy(&runtime, self.root.join(Self::RUNTIME))?;
		format!("laid out {} in {}\n", self.source, self.root).xok()
	}

	/// Lays out the package, answering the runtime it declares for the board.
	async fn lay_out_package(&self, world: &AsyncWorld) -> Result<Runtime> {
		if fs_ext::exists(&self.root)? {
			fs_ext::remove(&self.root)?;
		}

		// compiled into memory, then each branch written back as a directory
		let source = BlobStore::new(FsStore::new(self.source.clone()));
		let parsers =
			world.with(|world: &mut World| DocParsers::of(world)).await;
		let entry =
			PackageCompiler::entry_in(&parsers, &source, &FwdPath::default())
				.await?;
		let compiler = Self::compiler(world).await;
		let package = compiler.compile(&source, &entry).await?.package;
		let folders = self.folders(&parsers, &compiler).await?;
		let sources = self.root.join(Self::SOURCES);
		let place = |folder: &AbsPath| {
			sources.join(PackageFolder::place(&folders, folder))
		};
		for PackageFolder {
			folder,
			entry,
			name,
		} in &folders
		{
			let dir = place(folder);
			fs_ext::create_dir_all(&dir)?;
			SourceSync::new(
				&BlobStore::new(FsStore::new(dir.clone())),
				entry,
				Branch::new(name.clone(), BranchName::MAIN),
			)
			.pull(&compiler.space_of(name.as_str())?)
			.await?;
		}
		let dir = place(&self.source);
		let laid_out = BlobStore::new(FsStore::new(dir.clone()));
		// relative, since the layout is read here and in the image
		let link = self.root.join(Self::PACKAGE);
		let target = link.parent().and_then(|beside| dir.strip_prefix(&beside));
		std::os::unix::fs::symlink(
			target.unwrap_or_default().as_str(),
			link.as_str(),
		)?;

		// a page's runtime is a file of the package, which serves it
		let (_, runtimes) =
			PackageCompiler::buildable_runtimes(world, &laid_out, &entry)
				.await?;
		let (web, native): (Vec<_>, Vec<_>) = runtimes
			.0
			.into_iter()
			.partition(|runtime| runtime.platform.is_web());
		RuntimeBuild::default()
			.build(&dir, &ExportRuntimes(web))
			.await?;

		// from what was laid out alone, as the image's runtime compiles it
		Self::compiler(world)
			.await
			.compile(&laid_out, &entry)
			.await?;
		self.write_programs(&parsers, &sources).await?;
		// what each synced at, which nothing in an image reads
		for PackageFolder { folder, .. } in &folders {
			fs_ext::remove(place(folder).join(".beet"))?;
		}
		let mut runtimes = native
			.into_iter()
			.filter(|runtime| runtime.platform == self.platform);
		match (runtimes.next(), runtimes.next()) {
			(Some(runtime), None) => runtime.xok(),
			(Some(_), Some(_)) => bevybail!(
				"package `{}` declares several {} runtimes, an image runs one",
				package.name,
				self.platform
			),
			(None, _) => bevybail!(
				"package `{}` declares no {} runtime, the board's platform",
				package.name,
				self.platform
			),
		}
	}

	/// Writes each program a document beneath `sources` opens, whether the
	/// package shows that document or not.
	async fn write_programs(
		&self,
		parsers: &DocParsers,
		sources: &AbsPath,
	) -> Result {
		let mut programs = BTreeSet::new();
		for file in ReadDir::files_recursive(sources)? {
			let media_type = MediaType::from_path(&file);
			if !parsers.reads(&media_type) {
				continue;
			}
			let bytes = MediaBytes::new(media_type, fs_ext::read(&file)?);
			programs.extend(PackageProgram::in_body(&parsers.body(&bytes)?));
		}
		let lines = programs
			.iter()
			.map(|program| format!("{program}\n"))
			.collect::<String>();
		fs_ext::write(self.root.join("..").join(Self::PROGRAMS), lines)?;
		OK
	}

	/// The package's folder, then that of each path dependency beneath it,
	/// as `compiler` compiled them.
	async fn folders(
		&self,
		parsers: &DocParsers,
		compiler: &PackageCompiler,
	) -> Result<Vec<PackageFolder>> {
		let mut folders = Vec::<PackageFolder>::new();
		let mut unread = vec![self.source.clone()];
		while let Some(folder) = unread.pop() {
			if folders.iter().any(|read| read.folder == folder) {
				continue;
			}
			let store = BlobStore::new(FsStore::new(folder.clone()));
			let entry =
				PackageCompiler::entry_in(parsers, &store, &FwdPath::default())
					.await?;
			let name = compiler.package(&store, &entry).await?.name;
			let dependencies =
				PackageLoader::new(compiler.space_of(name.as_str())?)
					.read(&name, &PackageVariant::Branch(BranchName::MAIN))
					.await?
					.dependencies()?;
			unread.extend(
				dependencies
					.0
					.values()
					.filter_map(|dependency| dependency.path.as_ref())
					.map(|path| folder.join(path)),
			);
			folders.push(PackageFolder {
				folder,
				entry,
				name,
			});
		}
		folders.xok()
	}

	/// A compiler reading what `world` does, writing into memory.
	async fn compiler(world: &AsyncWorld) -> PackageCompiler {
		let pds = PackageLoader::local_pds(&BlobStore::temp());
		world
			.with(|world: &mut World| PackageCompiler::of_world(world, pds))
			.await
	}
}

/// One package an image runs from.
#[derive(Debug, Clone)]
struct PackageFolder {
	/// Its folder on this machine.
	folder: AbsPath,
	/// Its entry in that folder.
	entry: FwdPath,
	name: PackageName,
}

impl PackageFolder {
	/// Where `folder` lies beneath the deepest folder holding all `folders`.
	fn place(folders: &[Self], folder: &AbsPath) -> SmolPath {
		let segments = folder.as_smol_path().segments();
		let shared = folders
			.iter()
			.map(|other| {
				other
					.folder
					.as_smol_path()
					.segments()
					.iter()
					.zip(&segments)
					.take_while(|(other, segment)| other == segment)
					.count()
			})
			.min()
			.unwrap_or_default();
		SmolPath::from_segments(&segments[shared..])
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A package of `files` laid out for `platform`, its runtime not built.
	async fn lay_out(
		dir: &TempDir,
		files: &[(&str, &str)],
		platform: Platform,
	) -> Result<Runtime> {
		let source = dir.join("source");
		for (path, text) in files {
			fs_ext::write(source.join(path), text)?;
		}
		let package = ImagePackage {
			source,
			root: dir.join("package"),
			platform,
			sysroot: dir.join("staging"),
			repository: dir.join("repository"),
		};
		<(AsyncPlugin, ScenePlugin)>::world()
			.run_async_local_then(async move |world| {
				package.lay_out_package(&world).await
			})
			.await
	}

	const ENTRY: &str = r#"<Package name="wall">
	<Runtime name="beet" platform="linux-arm64" features=["scene"]/>
	<Runtime name="beet" platform="linux-x64" features=["scene"]/>
	<Runtime name="beet-thin" platform="thin-web"/>
</Package>
<p>hello</p>"#;

	/// The package and the fragments of each image a board here declares.
	fn images(repository: &AbsPath) -> Vec<(String, Vec<String>)> {
		let parsers = DocParsers::of(&<(AsyncPlugin, ScenePlugin)>::world());
		ReadDir::dirs(repository.join("boards"))
			.unwrap()
			.into_iter()
			.map(|board| board.join("board.bsx"))
			.filter(|board| board.exists())
			.map(|board| {
				fs_ext::read(board)
					.unwrap()
					.xmap(|bytes| MediaBytes::new(MediaType::Bsx, bytes))
					.xmap(|board| parsers.body(&board).unwrap())
			})
			.flat_map(|body| {
				body.entities
					.values()
					.flat_map(|entity| entity.iter())
					.filter(|(key, _)| EntityBody::type_label(key) == "Image")
					.map(|(_, image)| image.clone())
					.collect::<Vec<_>>()
			})
			.filter_map(|image| {
				let image = image.as_map().ok()?;
				let package =
					image.get("package").ok()?.as_str().ok()?.to_string();
				let fragments = match image.get("fragments") {
					Ok(Value::List(names)) => {
						names.iter().map(|name| name.to_string()).collect()
					}
					_ => default(),
				};
				Some((package, fragments))
			})
			.collect()
	}

	/// Each package an image of this repository holds compiles from what is
	/// laid out for it alone, the packages it depends on among that, and opens
	/// the programs its image's fragments declare, as the image's audit holds
	/// it to.
	#[beet::test(timeout_ms = 60_000)]
	async fn lays_out_each_package_here() {
		let repository = AbsPath::workspace_root();
		let images = images(&repository);
		images.is_empty().xpect_false();
		for (source, fragments) in images {
			let mut declared = fragments
				.iter()
				.map(|name| {
					repository
						.join("images/fragments")
						.join(name)
						.join("additions.txt")
				})
				.filter_map(|file| fs_ext::read_to_string(file).ok())
				.flat_map(|text| {
					text.lines()
						.filter_map(|line| line.strip_prefix("program "))
						.map(str::to_string)
						.collect::<Vec<_>>()
				})
				.collect::<Vec<_>>();
			declared.sort();
			let dir = TempDir::new().unwrap();
			let package = ImagePackage {
				source: repository.join(source),
				root: dir.join("package"),
				platform: Platform::LinuxArm64,
				sysroot: dir.join("staging"),
				repository: repository.clone(),
			};
			// a workspace's collection names a type of its panes
			<(AsyncPlugin, ScenePlugin, PanesPlugin)>::world()
				.run_async_local_then(async move |world| {
					package.lay_out_package(&world).await
				})
				.await
				.unwrap();
			fs_ext::read_to_string(dir.join(ImagePackage::PROGRAMS))
				.unwrap()
				.lines()
				.map(str::to_string)
				.collect::<Vec<_>>()
				.xpect_eq(declared);
		}
	}

	#[beet::test]
	async fn lays_out_the_package_its_pages_runtime_and_nothing_beside() {
		let dir = TempDir::new().unwrap();
		let runtime = lay_out(
			&dir,
			&[
				("main.bsx", ENTRY),
				("notes/today.md", "# Today"),
				(".beet/pds/stale", "compiled elsewhere"),
				("target/debug/wall", "a cargo build"),
			],
			Platform::LinuxArm64,
		)
		.await
		.unwrap();
		runtime.platform.xpect_eq(Platform::LinuxArm64);
		let laid_out = dir.join("package").join(ImagePackage::PACKAGE);
		let mut files = ReadDir::files_recursive(&laid_out)
			.unwrap()
			.into_iter()
			.map(|file| {
				file.strip_prefix(laid_out.as_str())
					.unwrap()
					.to_string_lossy()
					.to_string()
			})
			.collect::<Vec<_>>();
		files.sort();
		files.xpect_eq(vec![
			"main.bsx".to_string(),
			"notes/today.md".to_string(),
			"runtime/beet-thin/thin-web/main.js".to_string(),
		]);
	}

	/// A dependency beside the package's checkout lies as it did from it, its
	/// own dependency too, read through what the link names.
	#[beet::test]
	async fn lays_out_path_dependencies() {
		let dir = TempDir::new().unwrap();
		lay_out(
			&dir,
			&[
				(
					"main.bsx",
					r#"<Package name="desk">
	<Dependency path="../shared/panes"/>
	<Runtime name="beet" platform="linux-arm64" features=["scene"]/>
</Package>
<Instance document="panes/Pane.bsx"/>"#,
				),
				(
					"../shared/panes/main.bsx",
					r#"<Package name="panes">
	<Dependency path="../marks"/>
	<Export path="Pane.bsx"/>
</Package>
<p>panes</p>"#,
				),
				(
					"../shared/panes/Pane.bsx",
					r#"<Instance document="marks/Mark.bsx"/>"#,
				),
				(
					"../shared/marks/main.bsx",
					r#"<Package name="marks"><Export path="Mark.bsx"/></Package><p>marks</p>"#,
				),
				("../shared/marks/Mark.bsx", "<b>x</b>"),
				(
					"../shared/marks/unshown.mdx",
					r#"<Route path="shell" {Shell{command:"/usr/bin/bash"}}/>"#,
				),
				("../shared/notes.md", "in no package"),
			],
			Platform::LinuxArm64,
		)
		.await
		.unwrap();
		let root = dir.join("package");
		std::fs::read_link(root.join(ImagePackage::PACKAGE).as_str())
			.unwrap()
			.to_string_lossy()
			.xpect_eq("sources/source");
		let sources = root.join(ImagePackage::SOURCES);
		let mut files = ReadDir::files_recursive(&sources)
			.unwrap()
			.into_iter()
			.map(|file| {
				file.strip_prefix(sources.as_str())
					.unwrap()
					.to_string_lossy()
					.to_string()
			})
			.collect::<Vec<_>>();
		files.sort();
		files.xpect_eq(vec![
			"shared/marks/Mark.bsx".to_string(),
			"shared/marks/main.bsx".to_string(),
			"shared/marks/unshown.mdx".to_string(),
			"shared/panes/Pane.bsx".to_string(),
			"shared/panes/main.bsx".to_string(),
			"source/main.bsx".to_string(),
		]);
		// what any of them opens is said beside the layout, never in it
		fs_ext::read_to_string(dir.join(ImagePackage::PROGRAMS))
			.unwrap()
			.xpect_eq("/usr/bin/bash\n");
	}

	#[beet::test]
	async fn refuses_a_package_the_image_cannot_run() {
		let dir = TempDir::new().unwrap();
		lay_out(&dir, &[("main.bsx", ENTRY)], Platform::MacosArm64)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("declares no macos-arm64 runtime");
		let twice = ENTRY
			.replace("linux-x64", "linux-arm64")
			.replacen("\"beet\"", "\"wall\"", 1);
		lay_out(&dir, &[("main.bsx", &twice)], Platform::LinuxArm64)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("several linux-arm64 runtimes");
	}
}
