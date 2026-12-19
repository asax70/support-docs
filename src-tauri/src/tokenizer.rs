pub const TOKENIZER_VERSION: &str = "cjk-bigram-v1";
pub const INDEX_SCHEMA_VERSION: i64 = 1;

pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

/// FTS tokens: CJK runs become overlapping bigrams (single char kept),
/// latin/digit/underscore runs become lower-case words.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_cjk(c) {
            let start = i;
            while i < chars.len() && is_cjk(chars[i]) {
                i += 1;
            }
            let run = &chars[start..i];
            if run.len() == 1 {
                tokens.push(run[0].to_string());
            } else {
                for pair in run.windows(2) {
                    tokens.push(pair.iter().collect::<String>());
                }
            }
        } else if c.is_ascii_alphanumeric() || c == '_' {
            let start = i;
            while i < chars.len() {
                let x = chars[i];
                if x.is_ascii_alphanumeric() || x == '_' {
                    i += 1;
                } else {
                    break;
                }
            }
            let run: String = chars[start..i].iter().collect();
            tokens.push(run.to_ascii_lowercase());
        } else {
            i += 1;
        }
    }
    tokens
}

pub fn tokens_to_text(tokens: &[String]) -> String {
    tokens.join(" ")
}