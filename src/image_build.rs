use beet::prelude::*;

/// The build of the image this runtime is in, ie `rpi3 f0b86a535a55`: its
/// board and its marker, the content hash of everything it is made from, as
/// text on a page. What a screen shows is then told apart from an earlier
/// boot's by looking at it.
///
/// Each image holds it at [`PATH`](Self::PATH), and a page rendered outside of
/// one fails to build this tag, naming that file.
///
/// ```bsx
/// <p>Build <ImageBuild/></p>
/// ```
#[template]
pub fn ImageBuild() -> Result<impl Bundle> {
	let text = ImageBuild::parse(&fs_ext::read_to_string(ImageBuild::PATH)?)?;
	rsx! { {text} }.xok()
}

impl ImageBuild {
	/// Where an image keeps its build, which its package serves at
	/// `/image/build`.
	pub const PATH: &'static str = "/usr/share/beet/image/build";

	/// The board and marker `text` names, as `images/post-build.sh` writes
	/// them.
	fn parse(text: &str) -> Result<String> {
		let fields = env_ext::parse_dotenv(text);
		let field = |name: &str| {
			fields
				.iter()
				.find(|(key, value)| key == name && !value.is_empty())
				.map(|(_, value)| value)
				.ok_or_else(|| bevyhow!("the image's build names no {name}"))
		};
		format!("{} {}", field("BEET_BOARD")?, field("BEET_BUILD")?).xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet::test]
	fn reads_the_board_and_marker() {
		ImageBuild::parse("BEET_BOARD=rpi3\nBEET_BUILD=f0b86a535a55\n")
			.unwrap()
			.xpect_eq("rpi3 f0b86a535a55");
		ImageBuild::parse("BEET_BOARD=rpi3\nBEET_BUILD=\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("BEET_BUILD");
	}
}
