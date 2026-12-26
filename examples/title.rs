use mediacogs::{ImageProcessor, MediaError, Text, text::TextBox};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), MediaError> {
    let title = Text::new("दिल्ली • Delhi", TextBox::tight());
    let png = ImageProcessor::new().execute(title.png()).await?;
    println!("Encoded {} bytes of PNG", png.len());
    Ok(())
}
