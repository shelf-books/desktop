// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

pub const MAX_RULES: usize = 2_000;
const MAX_DECLARATIONS: usize = 50;

const PROPERTIES: [&str; 9] = [
    "break-after",
    "break-before",
    "direction",
    "display",
    "font-style",
    "font-weight",
    "text-align",
    "vertical-align",
    "visibility",
];

pub type Declarations = Vec<(String, String)>;

/// What a selector asks for, or what an element has.
#[derive(Default)]
pub struct Names {
    pub tag: String,
    pub id: String,
    pub classes: Vec<String>,
}

impl Names {
    fn parse(selector: &str) -> Self {
        let mut names = Self::default();
        let parts = selector.replace('.', " .").replace('#', " #");
        for part in parts.split_whitespace().filter(|part| *part != "*") {
            match (part.strip_prefix('.'), part.strip_prefix('#')) {
                (Some(class), _) => names.classes.push(class.into()),
                (_, Some(id)) => names.id = id.into(),
                _ => names.tag = part.to_lowercase(),
            }
        }
        names
    }

    fn fit(&self, element: &Self) -> bool {
        (self.tag.is_empty() || self.tag == element.tag)
            && (self.id.is_empty() || self.id == element.id)
            && self
                .classes
                .iter()
                .all(|class| element.classes.contains(class))
    }

    fn weight(&self) -> usize {
        let id = usize::from(!self.id.is_empty());
        id * 10_000 + self.classes.len() * 100 + usize::from(!self.tag.is_empty())
    }
}

pub struct Rule {
    element: Names,
    ancestors: Vec<Names>,
    pub weight: usize,
    pub declarations: Declarations,
}

impl Rule {
    pub fn applies<'a>(
        &self,
        element: &Names,
        mut ancestors: impl Iterator<Item = &'a Names>,
    ) -> bool {
        self.element.fit(element)
            && self
                .ancestors
                .iter()
                .all(|names| ancestors.any(|it| names.fit(it)))
    }
}

/// Reads the rules that change meaning. At-rules are skipped, also `@media`.
pub fn rules(css: &str) -> Vec<Rule> {
    let css = without_comments(css);
    let mut rest = css.as_str();
    let mut rules = Vec::new();

    while let Some((before, block)) = rest.split_once('{') {
        let selectors = before.rsplit(';').next().unwrap_or_default().trim();
        if selectors.starts_with('@') {
            rest = after_block(block);
            continue;
        }

        let (body, after) = block.split_once('}').unwrap_or((block, ""));
        rest = after;
        let declarations = declarations(body);
        if declarations.is_empty() {
            continue;
        }
        let known = selectors
            .split(',')
            .filter(|it| !it.contains(['>', '+', '~', ':', '[']));
        for selector in known.take(MAX_RULES.saturating_sub(rules.len())) {
            let mut names = selector.split_whitespace().rev().map(Names::parse);
            let Some(element) = names.next() else {
                continue;
            };
            let ancestors: Vec<_> = names.collect();
            let weight =
                element.weight() + ancestors.iter().map(Names::weight).sum::<usize>();
            let declarations = declarations.clone();
            rules.push(Rule {
                element,
                ancestors,
                weight,
                declarations,
            });
        }
    }
    rules
}

pub fn declarations(body: &str) -> Declarations {
    body.split(';')
        .filter_map(|declaration| declaration.split_once(':'))
        .map(|(property, value)| {
            let value = value.to_lowercase().replace("!important", "");
            let property = property.trim().to_lowercase();
            (property.replace("page-", ""), value.trim().to_string())
        })
        .filter(|(property, value)| {
            PROPERTIES.contains(&property.as_str()) && value != "inherit"
        })
        .take(MAX_DECLARATIONS)
        .collect()
}

fn without_comments(css: &str) -> String {
    let (first, rest) = css.split_once("/*").unwrap_or((css, ""));
    let rest = rest.split("/*").filter_map(|part| part.split_once("*/"));
    std::iter::once(first)
        .chain(rest.map(|(_, after)| after))
        .collect()
}

fn after_block(block: &str) -> &str {
    let mut depth = 1;
    let end = block.find(|character| {
        match character {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        depth == 0
    });
    end.map_or("", |end| &block[end + 1..])
}
