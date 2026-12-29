//! CLRMamePro text DAT parser.
//!
//! Grammar (the part we use):
//!
//! ```text
//! file        := block*
//! block       := keyword '(' field* ')'
//! field       := key (word | quoted)
//!              | 'rom' '(' ... ')'          // nested block inside `game`
//! ```
//!
//! This is a tokenizer + recursive descent, not a regex: real-world clrmamepro
//! DATs put parentheses *inside* quoted names
//! (`rom ( name "Weird (Parens) [b1].bin" … )`), which breaks any regex that
//! tries to find the closing `)` (poc/README.md §"Parser gotchas").

use std::collections::HashMap;

use crm_core::dat::{Component, ComponentRole, Dat, DatGroup, DatSet, Release, ReleaseId};
use crm_core::Error;

use crate::fields;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Quoted(String),
    Open,
    Close,
}

/// Tokenizer. `"`-quoted strings survive verbatim (including `(` and `)`), with
/// `\"` and `\\` escapes resolved.
fn tokenize(input: &[u8]) -> Result<Vec<Token>, Error> {
    let text = String::from_utf8_lossy(input);
    let b: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();

    while i < b.len() {
        let c = b[i];
        match c {
            c if c.is_whitespace() => i += 1,
            '(' => {
                out.push(Token::Open);
                i += 1;
            }
            ')' => {
                out.push(Token::Close);
                i += 1;
            }
            '"' => {
                i += 1;
                let mut s = String::new();
                loop {
                    match b.get(i) {
                        None => {
                            return Err(Error::Dat {
                                path: None,
                                reason: "unterminated quoted string".into(),
                            });
                        }
                        Some('\\') => {
                            s.push(b.get(i + 1).copied().unwrap_or('\\'));
                            i += 2;
                        }
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                out.push(Token::Quoted(s));
            }
            _ => {
                let start = i;
                while i < b.len()
                    && !b[i].is_whitespace()
                    && b[i] != '('
                    && b[i] != ')'
                    && b[i] != '"'
                {
                    i += 1;
                }
                out.push(Token::Word(b[start..i].iter().collect()));
            }
        }
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn done(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    /// Parse blocks until EOF or a stray `)`.
    fn parse_blocks(
        &mut self,
        mut on_block: impl FnMut(String, Vec<(String, String)>, Vec<PendingRom>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        while !self.done() {
            match self.peek().cloned().unwrap() {
                Token::Word(word) => {
                    self.pos += 1;
                    if !matches!(self.peek(), Some(Token::Open)) {
                        // Bare key/value at top level (some DATs write
                        // `clrmamepro name "x"` without parens): consume the value
                        // and ignore the pair rather than failing the whole file.
                        if matches!(self.peek(), Some(Token::Quoted(_)) | Some(Token::Word(_))) {
                            self.pos += 1;
                        }
                        continue;
                    }
                    self.pos += 1;
                    let (fields, roms) = self.parse_block_body()?;
                    on_block(word, fields, roms)?;
                }
                Token::Close => {
                    return Err(Error::Dat {
                        path: None,
                        reason: "unexpected ')'".into(),
                    });
                }
                Token::Open => {
                    return Err(Error::Dat {
                        path: None,
                        reason: "expected a block keyword".into(),
                    });
                }
                Token::Quoted(s) => {
                    return Err(Error::Dat {
                        path: None,
                        reason: format!("expected a block keyword, found {s:?}"),
                    });
                }
            }
        }
        Ok(())
    }

    /// Consume `key value` pairs and nested `rom ( … )` blocks up to the matching
    /// `)` (nesting-aware, so `rom` blocks inside a game work).
    fn parse_block_body(&mut self) -> Result<BlockBody, Error> {
        let mut fields = Vec::new();
        let mut roms = Vec::new();
        loop {
            match self.peek().cloned() {
                None => {
                    return Err(Error::Dat {
                        path: None,
                        reason: "unexpected end of file inside block".into(),
                    });
                }
                Some(Token::Close) => {
                    self.pos += 1;
                    return Ok((fields, roms));
                }
                Some(Token::Word(word)) => {
                    self.pos += 1;
                    if word.eq_ignore_ascii_case("rom") && matches!(self.peek(), Some(Token::Open))
                    {
                        self.pos += 1;
                        let (rom_fields, _) = self.parse_block_body()?;
                        roms.push(PendingRom::from_fields(rom_fields));
                        continue;
                    }
                    match self.peek().cloned() {
                        Some(Token::Quoted(s)) => {
                            self.pos += 1;
                            fields.push((word, s));
                        }
                        Some(Token::Word(v)) => {
                            self.pos += 1;
                            fields.push((word, v));
                        }
                        other => {
                            return Err(Error::Dat {
                                path: None,
                                reason: format!(
                                    "expected a value for {word:?}, found {:?}",
                                    other.map(|t| match t {
                                        Token::Word(w) => format!("word {w:?}"),
                                        Token::Quoted(q) => format!("quoted {q:?}"),
                                        Token::Open => "'('".to_string(),
                                        Token::Close => "')'".to_string(),
                                    })
                                ),
                            });
                        }
                    }
                }
                Some(Token::Open) => {
                    return Err(Error::Dat {
                        path: None,
                        reason: "unexpected '(' in block body".into(),
                    });
                }
                Some(Token::Quoted(q)) => {
                    return Err(Error::Dat {
                        path: None,
                        reason: format!("expected key, found {q:?}"),
                    });
                }
            }
        }
    }
}

/// (fields, nested `rom` blocks) found inside one `game ( … )` / `rom ( … )`.
type BlockBody = (Vec<(String, String)>, Vec<PendingRom>);

struct PendingRom {
    fields: HashMap<String, String>,
}

impl PendingRom {
    fn from_fields(fields: Vec<(String, String)>) -> PendingRom {
        PendingRom {
            fields: fields.into_iter().collect(),
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    fn into_component(self, total: usize) -> Component {
        let name = self.get("name").unwrap_or_default().to_string();
        Component {
            // clrmamepro has no role attribute: a nested `rom` block *is* the
            // multi-file signal, and roles come from the file name.
            role: role_for(total, &name),
            name,
            size: self.get("size").and_then(fields::size),
            crc32: self.get("crc").and_then(fields::crc),
            md5: self.get("md5").and_then(fields::hash),
            sha1: self.get("sha1").and_then(fields::hash),
            header: None,
            merged: fields::flag(self.get("merge").unwrap_or("")),
        }
    }
}

/// Role of one component of a release with `total` components: name inference
/// only for sets, since a lone file is a ROM whatever it is called.
fn role_for(total: usize, name: &str) -> ComponentRole {
    if total <= 1 {
        fields::sole_role()
    } else {
        fields::role(name)
    }
}

pub fn parse_cmpro<R: std::io::Read>(r: R, group: DatGroup) -> Result<Dat, Error> {
    let bytes = crate::sniff::read_all(r)?;
    let tokens = tokenize(&bytes)?;
    let mut parser = Parser { tokens, pos: 0 };

    let mut set = DatSet::unknown(group);
    let mut releases: Vec<Release> = Vec::new();
    let mut current: Option<PendingGame> = None;

    parser.parse_blocks(|keyword, fields, roms| {
        match keyword.to_ascii_lowercase().as_str() {
            "clrmamepro" | "header" => {
                apply_set_fields(&mut set, &fields);
                Ok(())
            }
            "game" | "machine" | "software" => {
                // A file may hold several game blocks; flush the previous one
                // before starting the next.
                if let Some(prev) = current.take() {
                    releases.push(prev.into_release(releases.len() as u32));
                }
                current = Some(PendingGame::new(&fields, roms));
                Ok(())
            }
            // `release ( … )`, `disk ( … )`, `bios ( … )`: known, not modeled yet.
            _ => Ok(()),
        }
    })?;

    if let Some(game) = current.take() {
        releases.push(game.into_release(releases.len() as u32));
    }

    if releases.is_empty() {
        return Err(Error::DatInvalid {
            path: None,
            reason: "no game/machine blocks found".into(),
        });
    }

    Ok(Dat { set, releases })
}

struct PendingGame {
    name: String,
    description: Option<String>,
    parent_name: Option<String>,
    comment: Option<String>,
    components: Vec<Component>,
}

impl PendingGame {
    fn new(fields: &[(String, String)], roms: Vec<PendingRom>) -> PendingGame {
        let get = |k: &str| {
            fields
                .iter()
                .find(|(f, _)| f.eq_ignore_ascii_case(k))
                .map(|(_, v)| v.clone())
        };
        PendingGame {
            name: get("name").unwrap_or_default(),
            description: get("description"),
            parent_name: get("cloneof").or_else(|| get("romof")),
            comment: get("comment"),
            components: {
                let n = roms.len();
                roms.into_iter().map(|r| r.into_component(n)).collect()
            },
        }
    }

    fn into_release(self, id: u32) -> Release {
        Release {
            id: ReleaseId(id),
            name: if self.name.is_empty() {
                self.description.clone().unwrap_or_default()
            } else {
                self.name
            },
            parsed: None,
            components: self.components,
            parent_name: self.parent_name,
            comment: self.comment.or(self.description),
        }
    }
}

fn apply_set_fields(set: &mut DatSet, fields: &[(String, String)]) {
    for (k, v) in fields {
        match k.to_ascii_lowercase().as_str() {
            "name" => set.name = v.clone(),
            "description" => set.description = Some(v.clone()),
            "version" => set.version = Some(v.clone()),
            "author" => set.author = Some(v.clone()),
            "homepage" => set.homepage = Some(v.clone()),
            "comment" => set.comment = Some(v.clone()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_keeps_parens_inside_quotes() {
        let toks = tokenize(b"rom ( name \"Weird (Parens) [b1].bin\" size 2048 )").unwrap();
        assert_eq!(
            toks,
            vec![
                Token::Word("rom".into()),
                Token::Open,
                Token::Word("name".into()),
                Token::Quoted("Weird (Parens) [b1].bin".into()),
                Token::Word("size".into()),
                Token::Word("2048".into()),
                Token::Close,
            ]
        );
    }

    #[test]
    fn tokenizer_resolves_escapes_and_rejects_unterminated() {
        assert_eq!(
            tokenize(br#"name "say \"hi\" (ok)""#).unwrap()[1],
            Token::Quoted("say \"hi\" (ok)".into())
        );
        assert!(tokenize(b"name \"unterminated").is_err());
    }

    #[test]
    fn nested_rom_blocks_are_not_confused_with_the_game_close() {
        let src = br#"clrmamepro ( name "Sys" version "1" )
game ( name "Multi" romof "Parent"
  rom ( name "a.bin" size 4 crc 00000001 )
  rom ( name "b (track 2).bin" size 4 crc 00000002 )
)"#;
        let dat = parse_cmpro(src.as_slice(), DatGroup::Libretro).unwrap();
        assert_eq!(dat.set.name, "Sys");
        assert_eq!(dat.releases.len(), 1);
        let r = &dat.releases[0];
        assert_eq!(r.components.len(), 2);
        assert_eq!(r.parent_name.as_deref(), Some("Parent"));
        assert_eq!(r.components[1].role, crm_core::dat::ComponentRole::Track);
    }

    #[test]
    fn missing_close_paren_is_an_error() {
        let err = parse_cmpro(b"game ( name \"x\"".as_slice(), DatGroup::Libretro).unwrap_err();
        assert!(err.to_string().contains("end of file"), "{err}");
    }

    #[test]
    fn no_games_is_invalid() {
        let err = parse_cmpro(
            b"clrmamepro ( name \"x\" )\n".as_slice(),
            DatGroup::Libretro,
        )
        .unwrap_err();
        assert!(err.to_string().contains("no game"), "{err}");
    }
}
