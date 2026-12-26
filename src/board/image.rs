use beet::prelude::*;

/// What a board boots, built whole: its kernel, the shared [`Userspace`], a
/// Beet runtime and the package it runs, with each [`ImageFragment`] it names
/// added. Authored beneath its [`Board`], each image has a build directory
/// and a build marker of its own. The one named [`BASE`](Self::BASE) is what every
/// verb takes where none is named.
///
/// [`Userspace`]: crate::prelude::Userspace
/// [`Board`]: crate::prelude::Board
///
/// ```bsx
/// <Image name="base" package="images/packages/base"/>
/// <Image name="screen" fragments=["screen"] package="images/packages/screen"/>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct Image {
	/// The image's name, its folder under the board's in `out/`.
	pub name: SmolStr,
	/// The fragments it adds to the shared userspace, by name, each applied
	/// over the one before.
	#[reflect(default)]
	pub fragments: Vec<SmolStr>,
	/// The folder of the package its runtime runs, relative to this
	/// repository, whose entry declares the one `<Runtime>` built for the
	/// board's platform. The package answers `/image/build` with the image's
	/// build marker, which readiness waits for. An image without one runs no
	/// runtime.
	#[reflect(default)]
	pub package: Option<SmolStr>,
}

impl Default for Image {
	fn default() -> Self {
		Self {
			name: Self::BASE.into(),
			fragments: Vec::new(),
			package: None,
		}
	}
}

impl Image {
	/// The image a verb takes where none is named.
	pub const BASE: &'static str = "base";

	/// The one of `images`, `board`'s own, named `name`.
	pub(super) fn named<'a>(
		board: &str,
		images: &[&'a Self],
		name: &str,
	) -> Result<&'a Self> {
		let mut found = images.iter().filter(|image| image.name == name);
		match (found.next(), found.next()) {
			(Some(image), None) => (*image).xok(),
			(Some(_), Some(_)) => {
				bevybail!("board `{board}` declares several `{name}` images")
			}
			(None, _) => bevybail!(
				"board `{board}` declares no `{name}` image, only: {}",
				images
					.iter()
					.map(|image| image.name.as_str())
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// The fragments it names, in order, among `declared`.
	pub(super) fn resolve(
		&self,
		declared: &[ImageFragment],
	) -> Result<Vec<ImageFragment>> {
		check_folder(&self.name)?;
		let mut resolved = Vec::<ImageFragment>::new();
		for name in &self.fragments {
			check_folder(name)?;
			if resolved.iter().any(|fragment| &fragment.name == name) {
				bevybail!("image `{}` names `{name}` twice", self.name);
			}
			let mut found =
				declared.iter().filter(|fragment| &fragment.name == name);
			match (found.next(), found.next()) {
				(Some(fragment), None) => resolved.push(fragment.clone()),
				(Some(_), Some(_)) => {
					bevybail!("fragment `{name}` is declared several times")
				}
				(None, _) => bevybail!(
					"image `{}` names the fragment `{name}`, which nothing declares",
					self.name
				),
			}
		}
		resolved.xok()
	}
}

/// Part of an image's declaration several images include. Its folder,
/// `images/fragments/<name>/`, holds any of `buildroot.config`, the packages
/// it adds, `linux.config`, the kernel symbols it sets, `users.table`, the
/// accounts it adds, `patches/<package>/`, its fixes to one, `overlay/`, its
/// units and files, and `additions.txt`, the packages, drivers, enabled units,
/// accounts, setuid files and libraries it adds past the others, which the
/// image's audit holds it to.
///
/// ```bsx
/// <ImageFragment name="screen" devices=["Screen", "Keyboard", "Pointer"]/>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct ImageFragment {
	/// The fragment's name, its folder under `images/fragments/`.
	pub name: SmolStr,
	/// The devices it drives, which a guest its image is tested in is given.
	#[reflect(default)]
	pub devices: Vec<GuestDevice>,
}

impl ImageFragment {
	/// The fragment `name`, asking a guest for no device.
	pub fn new(name: impl Into<SmolStr>) -> Self {
		Self {
			name: name.into(),
			devices: Vec::new(),
		}
	}
}

/// A device a guest has only where an [`ImageFragment`] asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum GuestDevice {
	/// A display, which a test reads as a screenshot.
	Screen,
	/// A keyboard, which a test presses.
	Keyboard,
	/// A pointer reporting where it is on the screen, which a test moves.
	Pointer,
}

/// Refuses a name that is not one folder's, by the rules of a
/// [`PackageName`].
fn check_folder(name: &str) -> Result<()> {
	if !PackageName::is_canonical(name) {
		bevybail!(
			"`{name}` names no folder, use lowercase words joined by `-`, the first starting with a letter"
		);
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	fn image(fragments: &[&str]) -> Image {
		Image {
			name: "wall".into(),
			fragments: fragments.iter().map(|name| (*name).into()).collect(),
			package: None,
		}
	}

	#[beet::test]
	fn refuses_a_fragment_it_cannot_resolve() {
		let declared =
			[ImageFragment::new("screen"), ImageFragment::new("sound")];
		image(&["sound", "screen"])
			.resolve(&declared)
			.unwrap()
			.xpect_eq(vec![
				ImageFragment::new("sound"),
				ImageFragment::new("screen"),
			]);
		for (names, refusal) in [
			(&["camera"][..], "which nothing declares"),
			(&["screen", "screen"], "names `screen` twice"),
			(&["../screen"], "names no folder"),
		] {
			image(names)
				.resolve(&declared)
				.unwrap_err()
				.to_string()
				.xpect_contains(refusal);
		}
		image(&["screen"])
			.resolve(&[
				ImageFragment::new("screen"),
				ImageFragment::new("screen"),
			])
			.unwrap_err()
			.to_string()
			.xpect_contains("declared several times");
	}

	#[beet::test]
	fn names_one_of_the_boards_images() {
		let (base, wall) = (Image::default(), image(&[]));
		Image::named("virt", &[&base, &wall], "wall")
			.unwrap()
			.xpect_eq(wall.clone());
		Image::named("virt", &[&base, &wall], "tv")
			.unwrap_err()
			.to_string()
			.xpect_contains("no `tv` image, only: base, wall");
		Image::named("virt", &[&wall, &wall], "wall")
			.unwrap_err()
			.to_string()
			.xpect_contains("several `wall` images");
	}
}
