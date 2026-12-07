use mycelium_proto::link::PromptAttachment;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const IMAGE_MEDIA_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
pub const ATTACHMENTS_FOLDER: &str = ".mycelium/attachments";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptCapabilities {
    pub image: bool,
    pub embedded_context: bool,
}

impl PromptCapabilities {
    pub fn from_initialize(result: &Value) -> PromptCapabilities {
        let capabilities = &result["agentCapabilities"]["promptCapabilities"];

        PromptCapabilities { image: capabilities["image"].as_bool() == Some(true), embedded_context: capabilities["embeddedContext"].as_bool() == Some(true) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SavedFile {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

pub struct RenderedPrompt {
    pub blocks: Vec<Value>,
    pub files: Vec<SavedFile>,
}

fn encoded_for_uri(name: &str) -> String {
    name.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-._".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect()
}

fn safe_file_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|character| if character.is_alphanumeric() || "-._ ".contains(character) { character } else { '_' }).collect();
    let trimmed = cleaned.trim_matches(['.', ' ']);

    if trimmed.is_empty() { "attachment".to_string() } else { trimmed.to_string() }
}

const INLINE_IMAGE_PREFIX: &str = "](/api/v1/attachments/";
const SHA_LENGTH: usize = 64;

enum Piece<'a> {
    Text(&'a str),
    Attachment(usize),
}

fn in_order<'a>(text: &'a str, attachments: &[PromptAttachment]) -> (Vec<Piece<'a>>, Vec<usize>) {
    let mut pieces = Vec::new();
    let mut placed = Vec::new();
    let mut copied = 0;
    let mut searched = 0;

    while let Some(found) = text[searched..].find(INLINE_IMAGE_PREFIX) {
        let link = searched + found;
        let sha_start = link + INLINE_IMAGE_PREFIX.len();
        let sha = text.get(sha_start..sha_start + SHA_LENGTH);
        let closes = text.get(sha_start + SHA_LENGTH..sha_start + SHA_LENGTH + 1) == Some(")");
        let opening = text[copied..link].rfind("![").map(|at| copied + at).filter(|at| !text[*at..link].contains(['\n', ']']));
        let index = sha.filter(|_| closes).and_then(|sha| attachments.iter().position(|attachment| attachment.sha256.as_deref() == Some(sha)));

        match (opening, index) {
            (Some(opening), Some(index)) if !placed.contains(&index) => {
                pieces.push(Piece::Text(&text[copied..opening]));
                pieces.push(Piece::Attachment(index));
                placed.push(index);
                copied = sha_start + SHA_LENGTH + 1;
                searched = copied;
            }
            _ => searched = sha_start,
        }
    }

    pieces.push(Piece::Text(&text[copied..]));

    (pieces, placed)
}

pub fn render(cwd: &Path, prompt_id: Uuid, text: &str, attachments: &[PromptAttachment], capabilities: PromptCapabilities) -> RenderedPrompt {
    use base64::Engine;

    let mut blocks = Vec::new();
    let mut files = Vec::new();
    let mut notes = Vec::new();
    let (pieces, placed) = in_order(text, attachments);
    let trailing = (0..attachments.len()).filter(|index| !placed.contains(index)).map(Piece::Attachment);

    for piece in pieces.into_iter().chain(trailing) {
        let index = match piece {
            Piece::Text(part) => {
                let part = if placed.is_empty() { part } else { part.trim_matches('\n') };

                if !part.is_empty() {
                    blocks.push(json!({"type": "text", "text": part}));
                }

                continue;
            }
            Piece::Attachment(index) => index,
        };
        let attachment = &attachments[index];
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&attachment.data) else {
            continue;
        };
        let as_image = capabilities.image && IMAGE_MEDIA_TYPES.contains(&attachment.media_type.as_str());
        let as_text = capabilities.embedded_context.then(|| std::str::from_utf8(&bytes).ok().filter(|text| !text.contains('\0'))).flatten();

        if as_image {
            blocks.push(json!({"type": "image", "data": attachment.data, "mimeType": attachment.media_type}));
        } else if let Some(file_text) = as_text {
            blocks.push(json!({"type": "resource", "resource": {"uri": format!("attachment:///{}", encoded_for_uri(&attachment.name)), "mimeType": attachment.media_type, "text": file_text}}));
        } else {
            let path = cwd.join(ATTACHMENTS_FOLDER).join(prompt_id.to_string()).join(format!("{}-{}", index + 1, safe_file_name(&attachment.name)));
            let note = format!("The person attached {} ({}). It is saved at {}.", attachment.name, attachment.media_type, path.display());

            if placed.contains(&index) {
                blocks.push(json!({"type": "text", "text": note}));
            } else {
                notes.push(note);
            }

            files.push(SavedFile { path, bytes });
        }
    }

    for note in notes {
        blocks.push(json!({"type": "text", "text": note}));
    }

    RenderedPrompt { blocks, files }
}

pub fn save(cwd: &Path, files: &[SavedFile]) -> std::io::Result<()> {
    let root = cwd.join(ATTACHMENTS_FOLDER);

    for file in files {
        if let Some(parent) = file.path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        std::fs::write(&file.path, &file.bytes)?;
    }

    if !files.is_empty()
        && let Some(hidden) = root.parent()
    {
        std::fs::write(hidden.join(".gitignore"), "*\n")?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn attachment(name: &str, media_type: &str, bytes: &[u8]) -> PromptAttachment {
        PromptAttachment { name: name.into(), media_type: media_type.into(), data: base64::engine::general_purpose::STANDARD.encode(bytes), sha256: None }
    }

    const BOTH: PromptCapabilities = PromptCapabilities { image: true, embedded_context: true };

    fn placed(name: &str, byte: u8) -> PromptAttachment {
        PromptAttachment { sha256: Some(format!("{byte:02x}").repeat(32)), ..attachment(name, "image/png", &[137, 80, 78, 71, byte]) }
    }

    fn link(attachment: &PromptAttachment) -> String {
        format!("![{}](/api/v1/attachments/{})", attachment.name, attachment.sha256.as_deref().unwrap_or_default())
    }

    #[test]
    fn images_placed_in_the_text_reach_the_agent_between_the_sentences_around_them() {
        let sheet = placed("sheet.png", 1);
        let phone = placed("phone.png", 2);
        let text = format!("The sheet has no edge:\n{}\nand on the phone the chips clip:\n{}", link(&sheet), link(&phone));

        let rendered = render(Path::new("/work"), Uuid::from_u128(1), &text, &[phone.clone(), sheet.clone()], BOTH);

        assert_eq!(
            rendered.blocks,
            [
                json!({"type": "text", "text": "The sheet has no edge:"}),
                json!({"type": "image", "data": sheet.data, "mimeType": "image/png"}),
                json!({"type": "text", "text": "and on the phone the chips clip:"}),
                json!({"type": "image", "data": phone.data, "mimeType": "image/png"}),
            ]
        );
    }

    #[test]
    fn an_attachment_the_text_does_not_place_follows_the_text() {
        let sheet = placed("sheet.png", 1);
        let notes = attachment("notes.md", "text/markdown", b"# Notes");
        let text = format!("See {}", link(&sheet));

        let rendered = render(Path::new("/work"), Uuid::from_u128(1), &text, &[notes, sheet.clone()], BOTH);

        assert_eq!(rendered.blocks[0], json!({"type": "text", "text": "See "}));
        assert_eq!(rendered.blocks[1], json!({"type": "image", "data": sheet.data, "mimeType": "image/png"}));
        assert_eq!(rendered.blocks[2]["type"], json!("resource"));
    }

    #[test]
    fn a_placed_image_the_agent_cannot_see_is_named_where_it_was_placed() {
        let sheet = placed("sheet.png", 1);
        let text = format!("Before\n{}\nAfter", link(&sheet));

        let rendered = render(Path::new("/work"), Uuid::from_u128(1), &text, &[sheet], PromptCapabilities::default());
        let texts: Vec<&str> = rendered.blocks.iter().filter_map(|block| block["text"].as_str()).collect();

        assert_eq!(texts.len(), 3);
        assert_eq!((texts[0], texts[2]), ("Before", "After"));
        assert!(texts[1].starts_with("The person attached sheet.png"), "{}", texts[1]);
    }

    fn render_with(attachments: &[PromptAttachment], capabilities: PromptCapabilities) -> RenderedPrompt {
        render(Path::new("/work"), Uuid::from_u128(1), "look", attachments, capabilities)
    }

    #[test]
    fn an_image_goes_out_as_an_image_block_when_the_agent_accepts_images() {
        let png = attachment("shot.png", "image/png", &[137, 80, 78, 71]);
        let rendered = render_with(std::slice::from_ref(&png), BOTH);

        assert_eq!(rendered.blocks, [json!({"type": "text", "text": "look"}), json!({"type": "image", "data": png.data, "mimeType": "image/png"})]);
        assert!(rendered.files.is_empty());
    }

    #[test]
    fn a_text_file_is_embedded_as_a_resource_when_the_agent_accepts_embedded_context() {
        let rendered = render_with(&[attachment("notes file.md", "text/markdown", b"# Notes")], BOTH);

        assert_eq!(
            rendered.blocks[1],
            json!({"type": "resource", "resource": {"uri": "attachment:///notes%20file.md", "mimeType": "text/markdown", "text": "# Notes"}})
        );
        assert!(rendered.files.is_empty());
    }

    #[test]
    fn what_the_agent_cannot_take_inline_is_saved_in_the_folder_and_named_in_the_prompt() {
        let none = PromptCapabilities::default();
        let rendered = render_with(&[attachment("../shot.png", "image/png", &[1, 2]), attachment("data.bin", "application/octet-stream", &[0, 159])], none);
        let folder = "/work/.mycelium/attachments/00000000-0000-0000-0000-000000000001";

        assert_eq!(rendered.files[0].path, PathBuf::from(format!("{folder}/1-_shot.png")));
        assert_eq!(rendered.files[1].path, PathBuf::from(format!("{folder}/2-data.bin")));
        assert_eq!(rendered.blocks[1]["text"], format!("The person attached ../shot.png (image/png). It is saved at {folder}/1-_shot.png."));
        assert_eq!(rendered.blocks.len(), 3);
    }

    #[test]
    fn a_binary_file_is_saved_even_when_the_agent_accepts_embedded_context() {
        let rendered = render_with(&[attachment("data.bin", "application/octet-stream", &[0, 159, 146])], BOTH);

        assert_eq!(rendered.files.len(), 1);
    }

    #[test]
    fn an_image_with_no_text_sends_no_empty_text_block() {
        let rendered = render(Path::new("/work"), Uuid::from_u128(1), "", &[attachment("a.png", "image/png", &[1])], BOTH);

        assert_eq!(rendered.blocks.len(), 1);
    }

    #[test]
    fn saved_files_are_written_under_a_folder_git_ignores() {
        let directory = tempfile::tempdir().unwrap();
        let rendered = render(directory.path(), Uuid::from_u128(1), "", &[attachment("a.bin", "application/octet-stream", &[0, 1])], PromptCapabilities::default());

        save(directory.path(), &rendered.files).unwrap();

        assert_eq!(std::fs::read(&rendered.files[0].path).unwrap(), [0, 1]);
        assert_eq!(std::fs::read_to_string(directory.path().join(".mycelium/.gitignore")).unwrap(), "*\n");
    }

    #[test]
    fn capabilities_are_read_from_the_initialize_result() {
        let result = json!({"agentCapabilities": {"promptCapabilities": {"image": true, "embeddedContext": false}}});

        assert_eq!(PromptCapabilities::from_initialize(&result), PromptCapabilities { image: true, embedded_context: false });
    }
}
