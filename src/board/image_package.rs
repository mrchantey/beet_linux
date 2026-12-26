use crate::prelude::*;
use beet::prelude::*;

/// An image's package and the runtime it declares, laid out as they lie in
/// the image: the package in [`PACKAGE`](Self::PACKAGE) and its runtime at
/// [`RUNTIME`](Self::RUNTIME), under `package/` in the image's build
/// directory, which `images/build.sh` copies over every layer's overlay.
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
	/// Where an image keeps its package, which its runtime compiles in
	/// memory as it boots, the root being read only.
	pub const PACKAGE: &'static str = "usr/share/beet/package";
	/// Where an image keeps its runtime.
	pub const RUNTIME: &'static str = "usr/bin/beet";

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
	/// laid out: the package's own files, as a compile lists them, with the
	/// runtimes its pages run in a browser, and the one runtime it declares
	/// for the board's platform, built against the image's sysroot. A package
	/// that does not compile from its own files alone is refused, since the
	/// image holds no other.
	pub async fn lay_out(&self, world: &AsyncWorld) -> Result<String> {
		// 1. the package's files and its pages' runtimes, and those alone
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
		let dir = self.root.join(Self::PACKAGE);
		fs_ext::create_dir_all(&dir)?;
		let laid_out = BlobStore::new(FsStore::new(dir.clone()));

		// compiled into memory, then its branch written back as a directory
		let source = BlobStore::new(FsStore::new(self.source.clone()));
		let parsers =
			world.with(|world: &mut World| DocParsers::of(world)).await;
		let entry =
			PackageCompiler::entry_in(&parsers, &source, &FwdPath::default())
				.await?;
		let compiler = Self::compiler(world).await;
		let package = compiler.compile(&source, &entry).await?.package;
		SourceSync::new(
			&laid_out,
			&entry,
			Branch::new(package.name.clone(), BranchName::MAIN),
		)
		.pull(&compiler.space_of(package.name.as_str())?)
		.await?;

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

		// from its own files alone, as the image's runtime compiles it
		Self::compiler(world)
			.await
			.compile(&laid_out, &entry)
			.await?;
		// what each synced at, which nothing in an image reads
		fs_ext::remove(dir.join(".beet"))?;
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

	/// A compiler reading what `world` does, writing into memory.
	async fn compiler(world: &AsyncWorld) -> PackageCompiler {
		let pds = PackageLoader::local_pds(&BlobStore::temp());
		world
			.with(|world: &mut World| PackageCompiler::of_world(world, pds))
			.await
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
