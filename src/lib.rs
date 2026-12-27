//! rust-sitemap checks a site's robots.txt and sitemap.xml, and generates sitemaps.
//!
//! The binary is a thin wrapper around [`cli::run`]; the modules below hold the pieces it uses.

pub mod check;
pub mod cli;
pub mod crawl;
pub mod fetch;
pub mod html;
pub mod report;
pub mod robots;
pub mod sitemap_xml;
pub mod url;
