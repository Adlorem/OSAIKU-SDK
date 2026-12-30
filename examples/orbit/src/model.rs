//! The document is a recipe, not a bitmap. Revisions never go backwards,
//! even when Undo restores the previous recipe.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Recipe {
    pub shape: u8,
    pub palette: u8,
    pub zoom: u8,
}
pub const START: [Recipe; 2] = [
    Recipe {
        shape: 0,
        palette: 0,
        zoom: 0,
    },
    Recipe {
        shape: 1,
        palette: 1,
        zoom: 1,
    },
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub tab: usize,
    pub revision: u64,
}
pub struct Document {
    pub recipe: Recipe,
    pub revision: u64,
    pub previous: Option<Recipe>,
}
impl Document {
    pub fn new(recipe: Recipe) -> Self {
        Self {
            recipe,
            revision: 0,
            previous: None,
        }
    }
    pub fn edit(&mut self, next: Recipe) {
        if next != self.recipe {
            self.previous = Some(self.recipe);
            self.revision += 1;
            self.recipe = next;
        }
    }
    pub fn ticket(&self, tab: usize) -> Ticket {
        Ticket {
            tab,
            revision: self.revision,
        }
    }
}
impl Ticket {
    pub fn valid(self, docs: &[Document; 2]) -> bool {
        docs[self.tab].revision == self.revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_change_to_the_source_document_invalidates_a_result() {
        let mut docs = START.map(Document::new);
        let work = docs[0].ticket(0);
        docs[1].edit(START[0]);
        assert!(work.valid(&docs));
        docs[0].edit(START[1]);
        docs[0].edit(START[0]);
        assert!(!work.valid(&docs));
    }
}
