use mediacogs::{ImageProcessor, MediaError, RenderText, TextBox};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), MediaError> {
    let mut png = Vec::new();
    ImageProcessor::new()
        .execute(RenderText::new(TextBox::tight(), "दिल्ली • Delhi", &mut png))
        .await?;
    println!("Encoded {} bytes of PNG", png.len());
    Ok(())
}
