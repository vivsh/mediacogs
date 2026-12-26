use super::{
    Execute, Image, ImageEncoding, ImageOutput, ImageProcessor, Request, Text, client::private,
    still, text_layout, thumbnail,
};
use crate::{Canvas, MediaError};
use ::image::RgbaImage;
use std::path::Path;

/// Immutable borrow of the composition to rasterize for one export.
#[derive(Debug, Clone, Copy)]
pub enum ImageSource<'a> {
    /// Crop, fit and composite an image plan.
    Image(&'a Image<'a>),
    /// Shape and paint a standalone text box.
    Text(&'a Text<'a>),
}

/// Encodes a borrowed composition to a new, verified byte vector.
#[derive(Debug)]
pub struct EncodeImage<'a> {
    source: ImageSource<'a>,
    encoding: ImageEncoding,
    bounds: Option<Canvas>,
}

/// Encodes a borrowed composition and publishes it to the caller's chosen destination.
#[derive(Debug)]
pub struct WriteImage<'a> {
    encode: EncodeImage<'a>,
    output: ImageOutput<'a>,
}

impl Image<'_> {
    /// Encodes this composition as a verified RGBA PNG.
    #[must_use]
    pub fn png(&self) -> EncodeImage<'_> {
        EncodeImage::new(ImageSource::Image(self), ImageEncoding::Png)
    }
    /// Encodes this composition as JPEG over white. Quality must be from 1 to 100.
    #[must_use]
    pub fn jpeg(&self, quality: u8) -> EncodeImage<'_> {
        EncodeImage::new(ImageSource::Image(self), ImageEncoding::Jpeg { quality })
    }
    /// Encodes this composition as lossless WebP with transparency.
    #[must_use]
    pub fn webp(&self) -> EncodeImage<'_> {
        EncodeImage::new(ImageSource::Image(self), ImageEncoding::WebP)
    }
}

impl Text<'_> {
    /// Shapes and encodes the text as a verified RGBA PNG.
    #[must_use]
    pub fn png(&self) -> EncodeImage<'_> {
        EncodeImage::new(ImageSource::Text(self), ImageEncoding::Png)
    }
    /// Shapes and encodes the text as JPEG over white. Quality must be from 1 to 100.
    #[must_use]
    pub fn jpeg(&self, quality: u8) -> EncodeImage<'_> {
        EncodeImage::new(ImageSource::Text(self), ImageEncoding::Jpeg { quality })
    }
    /// Shapes and encodes the text as lossless WebP with transparency.
    #[must_use]
    pub fn webp(&self) -> EncodeImage<'_> {
        EncodeImage::new(ImageSource::Text(self), ImageEncoding::WebP)
    }
}

impl<'a> EncodeImage<'a> {
    fn new(source: ImageSource<'a>, encoding: ImageEncoding) -> Self {
        Self {
            source,
            encoding,
            bounds: None,
        }
    }
    /// Returns the composition borrowed by this request.
    pub fn source(&self) -> ImageSource<'a> {
        self.source
    }
    /// Returns the format selected for this encode.
    pub fn encoding(&self) -> ImageEncoding {
        self.encoding
    }
    /// Returns the optional thumbnail bounds.
    pub fn bounds(&self) -> Option<Canvas> {
        self.bounds
    }
    /// Fits the composed pixels within both axes without padding or upscaling.
    /// Each bound must be from 1 to 4096.
    #[must_use]
    pub fn thumbnail(mut self, max_width: u32, max_height: u32) -> Self {
        self.bounds = Some(Canvas::new(max_width, max_height));
        self
    }
    /// Publishes to a new file after verification. Existing files are preserved.
    #[must_use]
    pub fn to_file<'r>(self, path: &'r (impl AsRef<Path> + ?Sized)) -> WriteImage<'r>
    where
        'a: 'r,
    {
        WriteImage {
            encode: self,
            output: ImageOutput::File(path.as_ref()),
        }
    }
    /// Replaces the vector only after successful encoding and verification.
    ///
    /// Pending writes hold exclusive access to the vector.
    ///
    /// ```compile_fail
    /// use mediacogs::{Canvas, Image};
    /// let image = Image::blank(Canvas::new(80, 60));
    /// let mut bytes = Vec::new();
    /// let first = image.png().to_buffer(&mut bytes);
    /// let second = image.webp().to_buffer(&mut bytes);
    /// drop((first, second));
    /// ```
    #[must_use]
    pub fn to_buffer<'r>(self, output: &'r mut Vec<u8>) -> WriteImage<'r>
    where
        'a: 'r,
    {
        WriteImage {
            encode: self,
            output: ImageOutput::Buffer(output),
        }
    }

    async fn raster(
        &self,
        #[cfg(feature = "ffmpeg")] processor: Option<&super::MediaProcessor>,
        op: &'static str,
    ) -> Result<(RgbaImage, (u32, u32)), MediaError> {
        still::validate_encoding(op, self.encoding)?;
        let bounds = self
            .bounds
            .map(|b| super::image::size(b, false, op))
            .transpose()?;
        let (pixels, dimensions) = match self.source {
            ImageSource::Image(image) => {
                still::raster(
                    #[cfg(feature = "ffmpeg")]
                    processor,
                    image.base(),
                    image.get_crop(),
                    image.get_fit(),
                    image.layers(),
                    op,
                )
                .await?
            }
            ImageSource::Text(text) => {
                let raster = text_layout::prepare(text.text(), text.style(), None, op, 0).await?;
                let dimensions = raster.dimensions();
                (raster, dimensions)
            }
        };
        if let Some(bounds) = bounds {
            return thumbnail::resize(op, pixels, 1., bounds).await;
        }
        Ok((pixels, dimensions))
    }

    async fn run(
        self,
        #[cfg(feature = "ffmpeg")] processor: Option<&super::MediaProcessor>,
    ) -> Result<Vec<u8>, MediaError> {
        let (pixels, dimensions) = self
            .raster(
                #[cfg(feature = "ffmpeg")]
                processor,
                Self::OPERATION,
            )
            .await?;
        still::encode_bytes(Self::OPERATION, self.encoding, pixels, dimensions).await
    }
}

impl<'a> WriteImage<'a> {
    /// Borrows the requested composition, encoding and bounds.
    pub fn encode(&self) -> &EncodeImage<'a> {
        &self.encode
    }
    /// Inspects the destination without gaining write access.
    pub fn output(&self) -> &ImageOutput<'a> {
        &self.output
    }

    #[cfg(feature = "testing")]
    pub(crate) fn into_output(self) -> ImageOutput<'a> {
        self.output
    }

    async fn run(
        self,
        #[cfg(feature = "ffmpeg")] processor: Option<&super::MediaProcessor>,
    ) -> Result<(), MediaError> {
        let (pixels, dimensions) = self
            .encode
            .raster(
                #[cfg(feature = "ffmpeg")]
                processor,
                Self::OPERATION,
            )
            .await
            .map_err(MediaError::before_publication)?;
        still::publish(
            Self::OPERATION,
            self.output,
            self.encode.encoding,
            pixels,
            dimensions,
        )
        .await
        .map_err(MediaError::before_publication)
    }
}

impl private::Sealed for EncodeImage<'_> {}
impl Request for EncodeImage<'_> {
    type Output = Vec<u8>;
    const OPERATION: &'static str = "encode_image";
}
impl private::Sealed for WriteImage<'_> {}
impl Request for WriteImage<'_> {
    type Output = ();
    const OPERATION: &'static str = "write_image";
}

impl Execute<EncodeImage<'_>> for ImageProcessor {
    async fn execute(&self, request: EncodeImage<'_>) -> Result<Vec<u8>, MediaError> {
        request
            .run(
                #[cfg(feature = "ffmpeg")]
                None,
            )
            .await
    }
}
impl Execute<WriteImage<'_>> for ImageProcessor {
    async fn execute(&self, request: WriteImage<'_>) -> Result<(), MediaError> {
        request
            .run(
                #[cfg(feature = "ffmpeg")]
                None,
            )
            .await
    }
}
#[cfg(feature = "ffmpeg")]
impl Execute<EncodeImage<'_>> for super::MediaProcessor {
    async fn execute(&self, request: EncodeImage<'_>) -> Result<Vec<u8>, MediaError> {
        request.run(Some(self)).await
    }
}
#[cfg(feature = "ffmpeg")]
impl Execute<WriteImage<'_>> for super::MediaProcessor {
    async fn execute(&self, request: WriteImage<'_>) -> Result<(), MediaError> {
        request.run(Some(self)).await
    }
}
