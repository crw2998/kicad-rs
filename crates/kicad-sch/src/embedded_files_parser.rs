//! Port of `EMBEDDED_FILES_PARSER::ParseEmbedded`
//! (`common/embedded_files.cpp:406`) — the `(embedded_files …)` section of
//! `.kicad_sch` / `.kicad_sym` files.
//!
//! The C++ runs a dedicated lexer (`embedded_files.keywords`) synchronized
//! with the caller's reader; here the caller's lexer is borrowed directly
//! and tokens are matched by text.  (Same approach as
//! `kicad-pcb::embedded_files_parser`, which this mirrors; the crates
//! deliberately do not depend on each other.)
//!
//! NOTE(kicad parity): the C++ decompresses + checksums each file as it is
//! added (`DecompressAndDecode`) and throws on checksum errors; checksum
//! verification is not ported (see kicad-eda COVERAGE), so the compressed
//! data is validated lazily by `EmbeddedFile::decompress_and_decode`.

use kicad_eda::embedded_files::{EmbeddedFile, EmbeddedFileType, EmbeddedFiles};
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::{DsnLexer, Keyword, Token};

/// `EMBEDDED_FILES_PARSER::ParseEmbedded( EMBEDDED_FILES* )`.
pub fn parse_embedded<K: Keyword>(
    lexer: &mut DsnLexer<'_, K>,
    files: &mut EmbeddedFiles,
) -> Result<(), Error> {
    // Embedded files are version 20240706+ and use bars as separator.
    let knows_bar = lexer.set_knows_bar(true);
    let result = parse_embedded_inner(lexer, files);
    lexer.set_knows_bar(knows_bar);
    result
}

fn parse_embedded_inner<K: Keyword>(
    lexer: &mut DsnLexer<'_, K>,
    files: &mut EmbeddedFiles,
) -> Result<(), Error> {
    let mut file: Option<EmbeddedFile> = None;

    loop {
        let token = lexer.next_tok()?;
        if token == Token::Right {
            break;
        }

        if token != Token::Left {
            return Err(lexer.expecting_tok(Token::Left));
        }

        lexer.next_tok()?;

        if lexer.curr_text() != "file" {
            return Err(lexer.expecting("file"));
        }

        if let Some(prev) = file.take() {
            files.files.push(prev);
        }

        loop {
            let token = lexer.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(lexer.expecting_tok(Token::Left));
            }

            lexer.next_tok()?;

            match lexer.curr_text() {
                "checksum" => {
                    let Some(f) = file.as_mut() else {
                        // C++ `Expecting( T_name )`
                        return Err(lexer.parse_error("Expecting 'name'"));
                    };

                    let tok = lexer.need_symbol_or_number()?;

                    if !tok.is_symbol() {
                        return Err(lexer.expecting("checksum data"));
                    }

                    f.data_hash = lexer.curr_text().to_string();
                    lexer.need_right()?;
                }
                "data" => {
                    let Some(f) = file.as_mut() else {
                        // C++ `Expecting( T_name )`
                        return Err(lexer.parse_error("Expecting 'name'"));
                    };

                    // No data in the file — due to a bug in the 9.0.0 writer
                    // the data section may be empty; the C++ catches the
                    // NeedBAR() PARSE_ERROR when the current token is RIGHT.
                    let tok = lexer.next_tok()?;
                    if tok == Token::Right {
                        continue;
                    }
                    if tok != Token::Bar {
                        return Err(lexer.expecting_tok(Token::Bar));
                    }

                    let mut token = lexer.next_tok()?;

                    while token != Token::Bar {
                        if !token.is_symbol() {
                            return Err(lexer.expecting("base64 file data"));
                        }

                        f.compressed_encoded_data.push_str(lexer.curr_text());
                        token = lexer.next_tok()?;
                    }

                    lexer.need_right()?;
                }
                "name" => {
                    // Duplicate 'name' tags are only logged in the C++.
                    lexer.need_symbol_or_number()?;

                    file = Some(EmbeddedFile {
                        name: lexer.curr_text().to_string(),
                        ..EmbeddedFile::default()
                    });
                    lexer.need_right()?;
                }
                "type" => {
                    let Some(f) = file.as_mut() else {
                        // C++ `Expecting( T_name )`
                        return Err(lexer.parse_error("Expecting 'name'"));
                    };

                    lexer.next_tok()?;

                    match EmbeddedFileType::from_token(lexer.curr_text()) {
                        Some(t) => f.file_type = t,
                        None => {
                            return Err(
                                lexer.expecting("datasheet, font, model, worksheet or other")
                            )
                        }
                    }

                    lexer.need_right()?;
                }
                _ => return Err(lexer.expecting("checksum, data or name")),
            }
        }
    }

    // Add the last file in the collection.
    if let Some(prev) = file.take() {
        files.files.push(prev);
    }

    Ok(())
}
