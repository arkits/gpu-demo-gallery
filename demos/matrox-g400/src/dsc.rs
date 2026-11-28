//! The Softimage scene description (.dsc, text "SDSC3.8"): the elements of each chapter
//! and the relations between them, read by the relations database (0x458080).
use std::collections::HashMap;

use crate::Error;

#[derive(Debug, Default, Clone)]
pub struct Element {
    /// "Mscen13H-cube4_1_1.1-0": database prefix, name, version.
    pub name: String,
    pub root: bool,
}

#[derive(Debug, Default)]
pub struct Scene {
    pub chapters: HashMap<String, Vec<Element>>,
    /// (from chapter, to chapter) -> (from index, to index, kind).
    pub relations: HashMap<(String, String), Vec<(usize, usize, u32)>>,
}

impl Scene {
    pub fn read(text: &str) -> Result<Self, Error> {
        let mut s = Self::default();
        let mut words = text.split_whitespace().peekable();
        if words.next() != Some("SDSC3.8") {
            return Err("not a scene description".into());
        }
        let mut section = "";
        while let Some(w) = words.next() {
            match w {
                "ELEMENTS" | "RELATIONS" | "ENVIRONMENT" => section = w,
                "CHAPTER" if section == "ELEMENTS" => {
                    let name = words.next().ok_or("cut short")?.to_string();
                    let mut list = Vec::new();
                    // NBELEM n, then "name [ROOT] ;" until EndOfCHAPTER.
                    while let Some(w) = words.next() {
                        match w {
                            "EndOfCHAPTER" => break,
                            "NBELEM" => {
                                words.next();
                            }
                            ";" => {}
                            "ROOT" => {
                                if let Some(e) = list.last_mut() {
                                    let e: &mut Element = e;
                                    e.root = true;
                                }
                            }
                            n => list.push(Element {
                                name: n.to_string(),
                                root: false,
                            }),
                        }
                    }
                    s.chapters.insert(name, list);
                }
                "CHAPTER" if section == "RELATIONS" => {
                    let from = words.next().ok_or("cut short")?.to_string();
                    words.next(); // CHAPTER
                    let to = words.next().ok_or("cut short")?.to_string();
                    let mut list = Vec::new();
                    let mut line: Vec<&str> = Vec::new();
                    for w in words.by_ref() {
                        match w {
                            "EndOfCHAPTER" => break,
                            ";" => {
                                if line.len() >= 3 {
                                    list.push((
                                        line[0].parse()?,
                                        line[1].parse()?,
                                        line[2].parse()?,
                                    ));
                                }
                                line.clear();
                            }
                            w => line.push(w),
                        }
                    }
                    s.relations.entry((from, to)).or_default().extend(list);
                }
                "EndOfRELATIONS" => section = "",
                _ => {}
            }
            if section == "ENVIRONMENT" {
                break;
            }
        }
        Ok(s)
    }

    pub fn chapter(&self, name: &str) -> &[Element] {
        self.chapters.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn relation(&self, from: &str, to: &str) -> &[(usize, usize, u32)] {
        self.relations
            .get(&(from.to_string(), to.to_string()))
            .map_or(&[], Vec::as_slice)
    }
}

/// "Mscen13H-cube4_1_1.1-0" -> "Mscen13H-cube4_1_1": the element without its version.
pub fn unversioned(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(a, _)| a)
}
