p = 'crates/dom/src/builder.rs'
s = open(p).read()

def rep(old, new):
    global s
    assert old in s, old[:70]
    s = s.replace(old, new, 1)

rep("    AfterAfterBody,\n}", "    AfterAfterBody,\n    /// Raw content of script/style/title/textarea etc. Returns to `orig` on the end tag.\n    Text,\n}")
rep("    skip_lf: bool,\n}", "    skip_lf: bool,\n    orig: Mode,\n    pop_head_after_text: bool,\n}")
rep("html: None, head: None, skip_lf: false };", "html: None, head: None, skip_lf: false, orig: Mode::Initial, pop_head_after_text: false };")
rep('''const IGNORED_IN_BODY''', '''const TEXT_IN_HEAD: &[&str] = &["title", "style", "script", "noframes"];
const IGNORED_IN_BODY''')
# whitespace splitting must not run in Text mode
rep("if !matches!(self.mode, Mode::InBody) {", "if !matches!(self.mode, Mode::InBody | Mode::Text) {")
rep('''            Mode::InBody | Mode::AfterBody | Mode::AfterAfterBody => {''', '''            Mode::Text => {
                self.insert_text(ws);
                Ok(())
            }
            Mode::InBody | Mode::AfterBody | Mode::AfterAfterBody => {''')
# helper to enter text mode
rep('''    fn token(&mut self''', '''    fn enter_text(&mut self, name: &str, attrs: Vec<(String, String)>) -> Result<(), ParseError> {
        self.insert_el(name, attrs)?;
        self.orig = self.mode;
        self.mode = Mode::Text;
        Ok(())
    }

    fn token(&mut self''')
# in head
rep('''                Token::StartTag { name, .. } if name == "head" => Ok(false),
                Token::StartTag { name, .. } if name == "template" => Err(ParseError::Unsupported("template")),''', '''                Token::StartTag { name, .. } if name == "head" => Ok(false),
                Token::StartTag { name, attrs, .. } if TEXT_IN_HEAD.contains(&name.as_str()) => {
                    self.enter_text(name, attrs.clone())?;
                    Ok(false)
                }
                Token::StartTag { name, .. } if name == "noscript" => Err(ParseError::Unsupported("noscript in head")),
                Token::StartTag { name, .. } if name == "template" => Err(ParseError::Unsupported("template")),''')
# after head
rep('''                Token::StartTag { name, .. } if name == "head" => Ok(false),
                Token::EndTag(n) if !["body", "html", "br"].contains(&n.as_str()) => Ok(false),
                _ => {
                    self.insert_el("body", vec![])?;''', '''                Token::StartTag { name, attrs, .. } if TEXT_IN_HEAD.contains(&name.as_str()) => {
                    // Spec: push head back on the stack, process in head, then remove it.
                    let h = self.head.unwrap();
                    self.open.push(h);
                    self.enter_text(name, attrs.clone())?;
                    self.pop_head_after_text = true;
                    Ok(false)
                }
                Token::StartTag { name, .. } if name == "head" => Ok(false),
                Token::EndTag(n) if !["body", "html", "br"].contains(&n.as_str()) => Ok(false),
                _ => {
                    self.insert_el("body", vec![])?;''')
# text mode step
rep('''            Mode::InBody => self.in_body(t),''', '''            Mode::InBody => self.in_body(t),
            Mode::Text => {
                match t {
                    Token::Text(s) => self.insert_text(s),
                    Token::EndTag(_) => {
                        self.open.pop();
                        if self.pop_head_after_text {
                            self.pop_head_after_text = false;
                            self.open.pop();
                        }
                        self.mode = self.orig;
                    }
                    // The tokenizer only emits text and the end tag inside raw content.
                    _ => {}
                }
                Ok(false)
            }''')
# in body
rep('''            n if HEAD_VOID.contains(&n) => self.insert_void(n, attrs)?,''', '''            n if HEAD_VOID.contains(&n) => self.insert_void(n, attrs)?,
            n if TEXT_IN_HEAD.contains(&n) || n == "iframe" || n == "noembed" => self.enter_text(n, attrs)?,
            "textarea" => {
                self.enter_text("textarea", attrs)?;
                self.skip_lf = true;
            }
            "xmp" => {
                self.close_p_if_in_button_scope();
                self.reconstruct()?;
                self.enter_text("xmp", attrs)?;
            }
            "plaintext" => {
                self.close_p_if_in_button_scope();
                self.enter_text("plaintext", attrs)?;
            }''')
open(p, 'w').write(s)
