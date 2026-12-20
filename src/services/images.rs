//! Decodificación de imágenes locales para la vista previa.
//!
//! Solo archivos del vault (nunca se descargan imágenes remotas). La imagen
//! se reduce a [`MAX_SIDE`] píxeles por lado como máximo: la vista previa
//! nunca la necesita mayor y así una foto de 50 megapíxeles no ocupa cientos
//! de megabytes de memoria de vídeo.

use std::fmt;
use std::path::Path;

use image::ImageReader;
use image::imageops::FilterType;

/// Lado máximo de la imagen decodificada.
pub const MAX_SIDE: u32 = 2048;
/// Tamaño máximo de archivo que se intenta decodificar.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Límite de memoria del decodificador (protege de imágenes malformadas).
const MAX_ALLOC: u64 = 512 * 1024 * 1024;

/// Píxeles RGBA (sin premultiplicar) listos para subir a una textura.
pub struct DecodedImage {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DecodedImage({}×{})", self.width, self.height)
    }
}

pub fn decode(path: &Path) -> Result<DecodedImage, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE_BYTES {
        return Err(format!(
            "la imagen ocupa más de {} MB",
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    let mut reader = ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut image = reader.decode().map_err(|e| e.to_string())?;
    if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
        image = image.resize(MAX_SIDE, MAX_SIDE, FilterType::Triangle);
    }
    let rgba = image.into_rgba8();
    Ok(DecodedImage {
        width: rgba.width() as usize,
        height: rgba.height() as usize,
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_downscales() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("grande.png");
        image::RgbaImage::from_pixel(4000, 1000, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();
        let img = decode(&path).unwrap();
        assert_eq!((img.width, img.height), (2048, 512));
        assert_eq!(img.rgba.len(), 2048 * 512 * 4);
        assert_eq!(&img.rgba[..4], &[10, 20, 30, 255]);

        let bad = dir.path().join("rota.png");
        std::fs::write(&bad, b"no soy una imagen").unwrap();
        assert!(decode(&bad).is_err());
    }
}
