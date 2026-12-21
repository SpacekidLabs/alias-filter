//! Dev only (`--features demo`): ALIAS FILTER as a standalone app, for screenshots.
fn main() {
    nih_plug::nih_export_standalone::<alias_filter::AliasFilter>();
}
