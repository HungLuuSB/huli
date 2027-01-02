//! Files added to a message. Huli keeps its own copy next to the chats, so a chat stays
//! complete when the original changes or goes away.

use crate::store::write;
use crate::table;
use base64::Engine;
use eframe::egui::ColorImage;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage, imageops::FilterType};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The longer side of a picture at most. The model does not see more detail than this.
const LONGEST_SIDE: u32 = 1536;
/// Smaller pictures are enlarged to this: below about 320 the model gets colors wrong.
const SHORTEST_SIDE: u32 = 512;
/// Pictures above this are packed again.
const LARGE_PICTURE: usize = 1024 * 1024;
/// A request holds at most 8 MiB, and packing a file as text adds a third.
const LARGEST_VIDEO: u64 = 5 * 1024 * 1024;
/// More text than this does not fit into the context.
const LARGEST_TEXT: usize = 256 * 1024;
pub const LARGEST_FILE: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
    Text,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub kind: Kind,
    /// The name of Huli's copy in its files folder.
    pub copy: String,
    /// Width and height of a picture.
    #[serde(default)]
    pub size: (u32, u32),
    /// About how much of the context a text takes.
    #[serde(default)]
    pub tokens: u64,
    /// The rows of its tables, as the names of CSV files. They lie in a folder next to the copy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<String>,
}

impl File {
    /// Each table of it: where it is, and how the commands of a chat find it.
    pub fn tables<'a>(&'a self, folder: &Path) -> impl Iterator<Item = (PathBuf, String)> + use<'a> {
        let folder = folder.join(tables_of(&self.copy));
        self.tables.iter().map(move |t| (folder.join(t), format!("{}{t}", table::PLACE)))
    }
}

/// The folder for the tables of a copy.
pub fn tables_of(copy: &str) -> String {
    format!("{}.tables", copy.rsplit_once('.').map_or(copy, |c| c.0))
}

pub enum Source {
    Path(PathBuf),
    Pixels(Arc<ColorImage>),
}

/// Reads a file, prepares it for the model and keeps a copy in `folder`.
pub fn add(source: Source, folder: &Path) -> Result<File, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (now, number) = (chrono::Local::now(), NEXT.fetch_add(1, Ordering::Relaxed));
    let copy = format!("{}-{number}", now.format("%Y%m%d-%H%M%S-%6f"));
    let mut tables = Vec::new();
    let (name, kind, bytes, extension, size) = match source {
        Source::Path(path) if is_table(&path) => {
            let (name, extension, bytes) = open_table(&path)?;
            // Two files with the same name are two files for the commands of the model.
            let mark = format!("{:x}", (now.timestamp_micros() as u64 / 1000 + number) % 4096);
            let all = table::read(&name, &extension, bytes, &mark).map_err(|e| format!("cannot add {name}: {e}"))?;
            for (table, text) in all.files {
                write(&folder.join(tables_of(&copy)).join(&table), text.as_bytes()).map_err(|e| format!("cannot keep a copy of {name}: {e}"))?;
                tables.push(table);
            }
            (name, Kind::Text, all.text.into_bytes(), "txt", (0, 0))
        }
        Source::Path(path) => read(&path)?,
        Source::Pixels(p) => {
            let raw = p.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
            let image = RgbaImage::from_raw(p.width() as u32, p.height() as u32, raw).ok_or("cannot read the picture")?;
            let (b, extension, size) = pack(image.into()).map_err(|e| format!("cannot read the picture: {e}"))?;
            ("picture".into(), Kind::Image, b, extension, size)
        }
    };
    let copy = format!("{copy}.{extension}");
    write(&folder.join(&copy), &bytes).map_err(|e| format!("cannot keep a copy of {name}: {e}"))?;
    let tokens = if kind == Kind::Text { bytes.len() as u64 / 4 } else { 0 };
    Ok(File { name, kind, copy, size, tokens, tables })
}

fn is_table(path: &Path) -> bool {
    path.extension().is_some_and(|e| table::TABLES.iter().any(|t| e.eq_ignore_ascii_case(t)))
}

/// The name, the ending and the content of a file with tables.
fn open_table(path: &Path) -> Result<(String, String, Vec<u8>), String> {
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let name = part(path.file_name());
    let bad = |e: &dyn std::fmt::Display| format!("cannot add {name}: {e}");
    let info = fs::metadata(path).map_err(|e| bad(&e))?;
    if !info.is_file() || info.len() > LARGEST_FILE {
        return Err(bad(&if info.is_file() { format!("it is larger than {} MB", LARGEST_FILE >> 20) } else { "it is not a file".into() }));
    }
    let bytes = fs::read(path).map_err(|e| bad(&e))?;
    Ok((name, part(path.extension()).to_lowercase(), bytes))
}

type Prepared = (String, Kind, Vec<u8>, &'static str, (u32, u32));

fn read(path: &Path) -> Result<Prepared, String> {
    let name = path.file_name().map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
    let bad = |e: &dyn std::fmt::Display| format!("cannot add {name}: {e}");
    let info = fs::metadata(path).map_err(|e| bad(&e))?;
    if !info.is_file() {
        return Err(bad(&"it is not a file"));
    }
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let video = ["mp4", "webm", "mov", "mkv"].into_iter().find(|v| *v == extension);
    let limit = if video.is_some() { LARGEST_VIDEO } else { LARGEST_FILE };
    if info.len() > limit {
        return Err(bad(&format!("it is larger than {} MB", limit >> 20)));
    }
    if extension == "pdf" {
        let text = pdf_text(path).map_err(|e| bad(&e))?;
        return text_file(name.clone(), text).map_err(|e| bad(&e));
    }
    let bytes = fs::read(path).map_err(|e| bad(&e))?;
    if let Some(extension) = video {
        return Ok((name, Kind::Video, bytes, extension, (0, 0)));
    }
    if image::guess_format(&bytes).is_ok() {
        let (bytes, extension, size) = picture(bytes).map_err(|e| bad(&e))?;
        return Ok((name, Kind::Image, bytes, extension, size));
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => text_file(name.clone(), text).map_err(|e| bad(&e)),
        _ => Err(bad(&"only text, tables, PDF, pictures and videos can be added")),
    }
}

fn text_file(name: String, text: String) -> Result<Prepared, String> {
    match text.len() {
        _ if text.trim().is_empty() => Err("it has no text".into()),
        0..=LARGEST_TEXT => Ok((name, Kind::Text, text.into_bytes(), "txt", (0, 0))),
        n => Err(format!("its text of {} KB does not fit into the context", n >> 10)),
    }
}

fn pdf_text(path: &Path) -> Result<String, String> {
    let out = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8"])
        .args([path, Path::new("-")])
        .output()
        .map_err(|_| "reading a PDF needs the program pdftotext (package poppler)")?;
    if !out.status.success() {
        return Err("the PDF cannot be read".into());
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if text.trim().is_empty() {
        return Err("the PDF has no text. If it is a scan, add pictures of its pages".into());
    }
    Ok(text)
}

/// The endings of pictures that can be added.
pub const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];

type Picture = (Vec<u8>, &'static str, (u32, u32));

/// Keeps a picture as it is when the server can take it, and packs it again otherwise.
fn picture(bytes: Vec<u8>) -> image::ImageResult<Picture> {
    let reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
    let extension = match reader.format() {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Jpeg) => "jpg",
        Some(ImageFormat::WebP) => "webp",
        _ => "",
    };
    let mut decoder = reader.into_decoder()?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    let (w, h) = (image.width(), image.height());
    let fits = (SHORTEST_SIDE..=LONGEST_SIDE).contains(&w.max(h)) && bytes.len() <= LARGE_PICTURE;
    if fits && !extension.is_empty() && turn == Orientation::NoTransforms {
        return Ok((bytes, extension, (w, h)));
    }
    image.apply_orientation(turn);
    pack(image)
}

fn pack(mut image: DynamicImage) -> image::ImageResult<Picture> {
    let side = image.width().max(image.height());
    let wanted = side.clamp(SHORTEST_SIDE, LONGEST_SIDE);
    if side != wanted {
        image = image.resize(wanted, wanted, FilterType::CatmullRom);
    }
    let size = (image.width(), image.height());
    let mut png = Vec::new();
    image.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
    if png.len() <= LARGE_PICTURE {
        return Ok((png, "png", size));
    }
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 92).encode_image(&image.to_rgb8())?;
    Ok((jpg, "jpg", size))
}

/// A small version of a kept picture, for the window.
pub fn thumbnail(path: &Path, side: u32) -> Option<ColorImage> {
    let image = image::load_from_memory(&fs::read(path).ok()?).ok()?;
    let small = if image.width().max(image.height()) > side { image.thumbnail(side, side) } else { image }.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], &small))
}

/// A picture that an extension has drawn, pixel by pixel.
pub fn frame(path: &Path) -> Option<ColorImage> {
    if fs::metadata(path).ok()?.len() > 64 * 1024 * 1024 {
        return None;
    }
    let mut reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(8192), Some(8192));
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], &image))
}

/// Only the colors of a picture, and about where they are, to lie behind a page.
pub fn blurred(path: &Path) -> Option<ColorImage> {
    let image = image::load_from_memory(&fs::read(path).ok()?).ok()?;
    let small = image.resize_exact(32, 32, FilterType::Triangle).blur(3.0);
    let mut large = small.resize_exact(256, 256, FilterType::CatmullRom).to_rgba8();
    // Bright places get darker, so that a white cover is no white page.
    for p in large.pixels_mut() {
        let light = p.0[..3].iter().map(|v| *v as f32).sum::<f32>() / 765.0;
        p.0[..3].iter_mut().for_each(|v| *v = (*v as f32 * (1.0 - 0.45 * light * light)) as u8);
    }
    Some(ColorImage::from_rgba_unmultiplied([256, 256], &large))
}

/// A picture of a project, to look at it.
pub struct Look {
    pub image: ColorImage,
    /// Its real width and height. The image is smaller when that is more than fits.
    pub size: (u32, u32),
    /// Whether something behind it shows through.
    pub clear: bool,
}

/// Reads a picture, at most this wide and high.
pub fn look(bytes: &[u8], side: u32) -> image::ImageResult<Look> {
    let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(turn);
    let size = (image.width(), image.height());
    let image = if size.0.max(size.1) > side { image.thumbnail(side, side) } else { image }.to_rgba8();
    let clear = image.pixels().any(|p| p[3] < 255);
    let image = ColorImage::from_rgba_unmultiplied([image.width() as usize, image.height() as usize], &image);
    Ok(Look { image, size, clear })
}

/// The text of a message with its text files, and its pictures and videos with their type
/// and bytes.
pub fn read_all(text: &str, files: &[File], folder: &Path) -> (String, Vec<(&'static str, String)>) {
    let mut all = String::new();
    let mut media = Vec::new();
    for f in files {
        let Ok(bytes) = fs::read(folder.join(&f.copy)) else {
            all += &format!("[the file {} is no longer there]\n\n", f.name);
            continue;
        };
        if f.kind == Kind::Text {
            all += &format!("<file name=\"{}\">\n{}\n</file>\n\n", f.name, String::from_utf8_lossy(&bytes).trim_end());
            continue;
        }
        let mime = match f.copy.rsplit('.').next() {
            Some("jpg") => "image/jpeg",
            Some("webp") => "image/webp",
            Some("mp4") => "video/mp4",
            Some("webm") => "video/webm",
            Some("mov") => "video/quicktime",
            Some("mkv") => "video/x-matroska",
            _ => "image/png",
        };
        media.push((mime, base64::engine::general_purpose::STANDARD.encode(bytes)));
    }
    (all + text, media)
}

/// The content of a message with files, in the server's format.
pub fn content(text: &str, files: &[File], folder: &Path) -> Value {
    let (all, media) = read_all(text, files, folder);
    if media.is_empty() {
        return all.into();
    }
    let part = |(mime, data): (&str, String)| {
        let part = if mime.starts_with("video/") { "video_url" } else { "image_url" };
        json!({"type": part, part: {"url": format!("data:{mime};base64,{data}")}})
    };
    let mut media: Vec<Value> = media.into_iter().map(part).collect();
    if !all.is_empty() {
        media.insert(0, json!({"type": "text", "text": all}));
    }
    media.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("huli-files-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = Vec::new();
        RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255])).write_to(&mut Cursor::new(&mut b), ImageFormat::Png).unwrap();
        b
    }

    #[test]
    fn pictures_get_a_size_the_model_reads_well() {
        let good = png(600, 200);
        assert_eq!(picture(good.clone()).unwrap(), (good, "png", (600, 200)));
        assert_eq!(picture(png(64, 32)).unwrap().2, (512, 256));
        let (_, extension, size) = picture(png(4000, 1000)).unwrap();
        assert_eq!((extension, size), ("png", (1536, 384)));
        let mut bmp = Vec::new();
        RgbaImage::new(20, 10).write_to(&mut Cursor::new(&mut bmp), ImageFormat::Bmp).unwrap();
        assert_eq!(picture(bmp).unwrap().1, "png", "the server does not take this format");
        assert!(picture(b"not a picture".to_vec()).is_err());
    }

    #[test]
    fn files_become_parts_of_the_message() {
        let dir = folder("parts");
        let kept = dir.join("kept");
        fs::write(dir.join("a.rs"), "fn main() {}\n").unwrap();
        fs::write(dir.join("b.bin"), [0u8, 159, 146, 150]).unwrap();
        fs::write(dir.join("empty.txt"), " \n").unwrap();
        let text = add(Source::Path(dir.join("a.rs")), &kept).unwrap();
        fs::write(dir.join("c.png"), png(30, 20)).unwrap();
        let image = add(Source::Path(dir.join("c.png")), &kept).unwrap();
        assert_eq!((image.kind, image.size), (Kind::Image, (512, 341)));
        assert_eq!(content("why?", std::slice::from_ref(&text), &kept), "<file name=\"a.rs\">\nfn main() {}\n</file>\n\nwhy?");
        let both = content("why?", &[text, image.clone()], &kept);
        assert!(both[0]["text"].as_str().unwrap().ends_with("</file>\n\nwhy?"));
        assert!(both[1]["image_url"]["url"].as_str().unwrap().starts_with("data:image/png;base64,iVBOR"));
        for (name, why) in [("b.bin", "only text"), ("empty.txt", "no text"), ("gone.txt", "No such file"), (".", "file")] {
            let e = add(Source::Path(dir.join(name)), &kept).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        fs::remove_file(kept.join(&image.copy)).unwrap();
        assert!(content("x", &[image], &kept).as_str().unwrap().contains("no longer there"));
        fs::remove_dir_all(dir).unwrap();
    }
}
