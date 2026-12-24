//! HTML parsing that gives up on a page built to exhaust the memory. The HTML standard has the
//! parser reopen every `<b>` or `<font>` left open in each paragraph that follows, with all its
//! attributes, so 100 KB of `<p><b id=1>x<p><b id=2>x…` would become gigabytes of elements.

use std::borrow::Cow;
use std::cell::Cell;

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tokenizer::TokenizerOpts;
use html5ever::tree_builder::TreeBuilderOpts;
use html5ever::{Attribute, ParseOpts, QualName, parse_document};

/// Elements and attributes one parse may create, about 300 MB with their text. A page at the
/// download limit reaches it with one every 7 bytes, the length of `<b></b>`; the densest of 275
/// real HTML files had one every 15.
const MAX_CREATED: usize = 750_000;

/// `None` when the page goes over [`MAX_CREATED`].
pub(super) fn parse<S: TreeSink + Default>(html: &str, scripting: bool) -> Option<S::Output> {
    let opts = ParseOpts {
        // Else the parser takes U+FEFF from the start of every chunk; `decode` took the page's.
        tokenizer: TokenizerOpts {
            discard_bom: false,
            ..Default::default()
        },
        tree_builder: TreeBuilderOpts {
            scripting_enabled: scripting,
            ..Default::default()
        },
    };
    let mut parser = parse_document(Counted::<S>::default(), opts);
    // One tag at a time, since each can reopen everything that was left open before it.
    for chunk in html.split_inclusive('>') {
        parser.process(chunk.into());
        if parser.tokenizer.sink.sink.created.get() > MAX_CREATED {
            return None;
        }
    }
    Some(parser.finish())
}

#[derive(Default)]
struct Counted<S> {
    tree: S,
    created: Cell<usize>,
}

impl<S: TreeSink> TreeSink for Counted<S> {
    type Handle = S::Handle;
    type Output = S::Output;
    type ElemName<'a>
        = S::ElemName<'a>
    where
        Self: 'a;

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        flags: ElementFlags,
    ) -> S::Handle {
        self.created.set(self.created.get() + 1 + attrs.len());
        self.tree.create_element(name, attrs, flags)
    }

    fn finish(self) -> S::Output {
        self.tree.finish()
    }

    /// Not kept: nothing reads them, and a page full of `<` has millions.
    fn parse_error(&self, _: Cow<'static, str>) {}

    fn get_document(&self) -> S::Handle {
        self.tree.get_document()
    }

    fn elem_name<'a>(&'a self, target: &'a S::Handle) -> S::ElemName<'a> {
        self.tree.elem_name(target)
    }

    fn create_comment(&self, text: StrTendril) -> S::Handle {
        self.tree.create_comment(text)
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> S::Handle {
        self.tree.create_pi(target, data)
    }

    fn append(&self, parent: &S::Handle, child: NodeOrText<S::Handle>) {
        self.tree.append(parent, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &S::Handle,
        prev: &S::Handle,
        child: NodeOrText<S::Handle>,
    ) {
        self.tree.append_based_on_parent_node(element, prev, child);
    }

    fn append_doctype_to_document(&self, name: StrTendril, public: StrTendril, system: StrTendril) {
        self.tree.append_doctype_to_document(name, public, system);
    }

    fn get_template_contents(&self, target: &S::Handle) -> S::Handle {
        self.tree.get_template_contents(target)
    }

    fn same_node(&self, x: &S::Handle, y: &S::Handle) -> bool {
        self.tree.same_node(x, y)
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.tree.set_quirks_mode(mode);
    }

    fn append_before_sibling(&self, sibling: &S::Handle, child: NodeOrText<S::Handle>) {
        self.tree.append_before_sibling(sibling, child);
    }

    fn add_attrs_if_missing(&self, target: &S::Handle, attrs: Vec<Attribute>) {
        self.tree.add_attrs_if_missing(target, attrs);
    }

    fn remove_from_parent(&self, target: &S::Handle) {
        self.tree.remove_from_parent(target);
    }

    fn reparent_children(&self, node: &S::Handle, new_parent: &S::Handle) {
        self.tree.reparent_children(node, new_parent);
    }

    fn is_mathml_annotation_xml_integration_point(&self, target: &S::Handle) -> bool {
        self.tree.is_mathml_annotation_xml_integration_point(target)
    }
}

#[cfg(test)]
mod tests {
    use markup5ever_rcdom::RcDom;

    use super::super::MAX_DOWNLOAD_BYTES;
    use super::*;

    #[test]
    fn a_page_at_the_download_limit_is_parsed() {
        let html = "<b></b>".repeat(MAX_DOWNLOAD_BYTES / "<b></b>".len());
        assert!(parse::<RcDom>(&html, true).is_some());
    }

    #[test]
    fn attributes_that_multiply_count() {
        let attributes: String = (0..2_000).map(|i| format!("a{i} ")).collect();
        let html = format!("<p><b {attributes}>{}", "<p>x".repeat(1_000));
        assert!(parse::<RcDom>(&html, true).is_none());
    }
}
