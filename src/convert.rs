//! Image decoding and encoding. Everything here works on local files only:
//! images are read from disk, converted in memory and written back to disk.

use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage};

/// File extensions the app accepts as input.
pub const INPUT_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "jfif", "webp", "bmp", "gif", "tif", "tiff", "ico", "tga", "qoi",
    "pbm", "pgm", "ppm", "pnm",
];

/// ICO files cannot hold images larger than 256×256.
const ICO_MAX_SIZE: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Png,
    Jpeg,
    WebP,
    Bmp,
    Gif,
    Tiff,
    Ico,
    Tga,
    Qoi,
}

impl OutputFormat {
    pub const ALL: [OutputFormat; 9] = [
        OutputFormat::Png,
        OutputFormat::Jpeg,
        OutputFormat::WebP,
        OutputFormat::Bmp,
        OutputFormat::Gif,
        OutputFormat::Tiff,
        OutputFormat::Ico,
        OutputFormat::Tga,
        OutputFormat::Qoi,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OutputFormat::Png => "PNG",
            OutputFormat::Jpeg => "JPEG",
            OutputFormat::WebP => "WebP",
            OutputFormat::Bmp => "BMP",
            OutputFormat::Gif => "GIF",
            OutputFormat::Tiff => "TIFF",
            OutputFormat::Ico => "ICO",
            OutputFormat::Tga => "TGA",
            OutputFormat::Qoi => "QOI",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            OutputFormat::Png => "png",
            OutputFormat::Jpeg => "jpg",
            OutputFormat::WebP => "webp",
            OutputFormat::Bmp => "bmp",
            OutputFormat::Gif => "gif",
            OutputFormat::Tiff => "tiff",
            OutputFormat::Ico => "ico",
            OutputFormat::Tga => "tga",
            OutputFormat::Qoi => "qoi",
        }
    }

    /// A short note shown under the format picker, if the format has a caveat.
    pub fn note(self) -> Option<&'static str> {
        match self {
            OutputFormat::Jpeg => Some("No transparency: transparent areas become white."),
            OutputFormat::WebP => Some("Lossless WebP."),
            OutputFormat::Gif => Some("Limited to 256 colours. Only the first frame is kept."),
            OutputFormat::Ico => Some("Images larger than 256×256 are scaled down."),
            _ => None,
        }
    }

    fn image_format(self) -> ImageFormat {
        match self {
            OutputFormat::Png => ImageFormat::Png,
            OutputFormat::Jpeg => ImageFormat::Jpeg,
            OutputFormat::WebP => ImageFormat::WebP,
            OutputFormat::Bmp => ImageFormat::Bmp,
            OutputFormat::Gif => ImageFormat::Gif,
            OutputFormat::Tiff => ImageFormat::Tiff,
            OutputFormat::Ico => ImageFormat::Ico,
            OutputFormat::Tga => ImageFormat::Tga,
            OutputFormat::Qoi => ImageFormat::Qoi,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConvertOptions {
    pub format: OutputFormat,
    /// JPEG quality, 1–100. Ignored by the other formats.
    pub jpeg_quality: u8,
    /// Where to write the result. `None` means next to the source file.
    pub output_dir: Option<PathBuf>,
}

pub fn is_supported_input(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| INPUT_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Expands dropped or picked paths: files are kept if they look like images,
/// folders contribute the images directly inside them (not recursively).
pub fn collect_inputs(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut result = Vec::new();
    for path in paths {
        if path.is_dir() {
            let Ok(entries) = fs::read_dir(path) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.is_file() && is_supported_input(path))
                .collect();
            files.sort();
            result.extend(files);
        } else if is_supported_input(path) {
            result.push(path.clone());
        }
    }
    result
}

/// Converts one image and returns the path of the newly written file.
/// Existing files are never overwritten; a numbered name is chosen instead.
pub fn convert_file(input: &Path, options: &ConvertOptions) -> Result<PathBuf> {
    let image = load_image(input)?;
    let bytes = encode(image, options)?;

    let dir = match &options.output_dir {
        Some(dir) => dir.clone(),
        None => input
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    let stem = input
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image");
    write_new_file(&dir, stem, options.format.extension(), &bytes)
}

fn load_image(path: &Path) -> Result<DynamicImage> {
    // Trust the file contents over the extension, so a mislabelled file still loads.
    let reader = ImageReader::open(path)
        .with_context(|| format!("Could not open {}", path.display()))?
        .with_guessed_format()
        .context("Could not read file")?;
    let mut decoder = reader
        .into_decoder()
        .context("Not a supported image format")?;
    // Phone photos are often stored sideways with an EXIF rotation flag.
    // Apply it now, because the output formats do not carry that flag over.
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).context("The image data is damaged")?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(image)
}

fn encode(image: DynamicImage, options: &ConvertOptions) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    match options.format {
        OutputFormat::Jpeg => {
            let rgb = flatten_onto_white(image);
            let quality = options.jpeg_quality.clamp(1, 100);
            JpegEncoder::new_with_quality(&mut out, quality)
                .encode_image(&rgb)
                .context("JPEG encoding failed")?;
        }
        // PNG and TIFF can store 16-bit and greyscale data, so keep the original pixels.
        OutputFormat::Png | OutputFormat::Tiff => {
            image
                .write_to(&mut out, options.format.image_format())
                .context("Encoding failed")?;
        }
        format => {
            let image = if format == OutputFormat::Ico {
                fit_within(image, ICO_MAX_SIZE)
            } else {
                image
            };
            // The remaining encoders only accept 8-bit RGB or RGBA input.
            let image = if image.color().has_alpha() || format == OutputFormat::Gif {
                DynamicImage::ImageRgba8(image.to_rgba8())
            } else {
                DynamicImage::ImageRgb8(image.to_rgb8())
            };
            image
                .write_to(&mut out, format.image_format())
                .with_context(|| format!("{} encoding failed", format.label()))?;
        }
    }
    Ok(out.into_inner())
}

/// JPEG has no alpha channel. Dropping alpha outright turns transparent areas
/// black (or reveals hidden pixels), so blend onto white like most tools do.
fn flatten_onto_white(image: DynamicImage) -> DynamicImage {
    if !image.color().has_alpha() {
        return DynamicImage::ImageRgb8(image.to_rgb8());
    }
    let rgba = image.to_rgba8();
    let mut background = RgbaImage::from_pixel(rgba.width(), rgba.height(), Rgba([255; 4]));
    image::imageops::overlay(&mut background, &rgba, 0, 0);
    DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(background).to_rgb8())
}

fn fit_within(image: DynamicImage, max: u32) -> DynamicImage {
    if image.width() <= max && image.height() <= max {
        image
    } else {
        image.resize(max, max, FilterType::Lanczos3)
    }
}

fn write_new_file(dir: &Path, stem: &str, extension: &str, bytes: &[u8]) -> Result<PathBuf> {
    if !dir.is_dir() {
        bail!("Output folder {} does not exist", dir.display());
    }
    for n in 0..10_000 {
        let name = if n == 0 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({n}).{extension}")
        };
        let path = dir.join(name);
        // `create_new` fails if the file exists, so we can never clobber
        // anything, even if another conversion picks the same name meanwhile.
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(err).context("Could not write the output file");
                }
                return Ok(path);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("Could not create a file in {}", dir.display()));
            }
        }
    }
    bail!("Too many files named {stem} in {}", dir.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "image-converter-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_rgba(width: u32, height: u32) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_fn(width, height, |x, y| {
            Rgba([(x * 7) as u8, (y * 5) as u8, 128, if x < width / 2 { 0 } else { 255 }])
        }))
    }

    fn options(format: OutputFormat) -> ConvertOptions {
        ConvertOptions {
            format,
            jpeg_quality: 90,
            output_dir: None,
        }
    }

    #[test]
    fn converts_png_to_every_format() {
        let dir = temp_dir("all");
        let input = dir.join("photo.png");
        sample_rgba(300, 200).save(&input).unwrap();

        for format in OutputFormat::ALL {
            let output = convert_file(&input, &options(format)).unwrap();
            assert_eq!(output.extension().unwrap(), format.extension());
            let decoded = image::open(&output)
                .unwrap_or_else(|err| panic!("{} output did not decode: {err}", format.label()));
            if format == OutputFormat::Ico {
                assert_eq!((decoded.width(), decoded.height()), (256, 171));
            } else {
                assert_eq!((decoded.width(), decoded.height()), (300, 200));
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn jpeg_turns_transparency_white() {
        let dir = temp_dir("jpeg");
        let input = dir.join("clear.png");
        RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 0]))
            .save(&input)
            .unwrap();
        let output = convert_file(&input, &options(OutputFormat::Jpeg)).unwrap();
        let pixel = image::open(output).unwrap().to_rgb8().get_pixel(8, 8).0;
        assert!(pixel.iter().all(|&c| c > 245), "expected white, got {pixel:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn never_overwrites_existing_files() {
        let dir = temp_dir("names");
        let input = dir.join("a.png");
        sample_rgba(4, 4).save(&input).unwrap();
        // Converting PNG to PNG would otherwise target the input itself.
        let first = convert_file(&input, &options(OutputFormat::Png)).unwrap();
        let second = convert_file(&input, &options(OutputFormat::Png)).unwrap();
        assert_eq!(first.file_name().unwrap(), "a (1).png");
        assert_eq!(second.file_name().unwrap(), "a (2).png");
        assert!(image::open(&input).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reports_damaged_input() {
        let dir = temp_dir("bad");
        let input = dir.join("broken.jpg");
        fs::write(&input, b"definitely not a jpeg").unwrap();
        assert!(convert_file(&input, &options(OutputFormat::Png)).is_err());
        assert!(!dir.join("broken.png").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn collects_images_from_folders() {
        let dir = temp_dir("collect");
        sample_rgba(2, 2).save(dir.join("b.png")).unwrap();
        fs::write(dir.join("a.JPG"), "only the extension is checked here").unwrap();
        fs::write(dir.join("notes.txt"), "hi").unwrap();
        let found = collect_inputs(&[dir.clone()]);
        let names: Vec<_> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["a.JPG", "b.png"]);
        fs::remove_dir_all(dir).unwrap();
    }
}
