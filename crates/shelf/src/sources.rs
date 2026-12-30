// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

//! Where the books of the catalogue come from. The README lists the same.

/// Name, licence and address of each.
pub const SOURCES: [(&str, &str, &str); 55] = [
    ("Open Library", "CC0", "https://openlibrary.org"),
    ("Wikidata", "CC0", "https://www.wikidata.org"),
    (
        "Project Gutenberg",
        "Public domain",
        "https://www.gutenberg.org",
    ),
    (
        "German National Library (DNB)",
        "CC0",
        "https://data.dnb.de/opendata/",
    ),
    (
        "National Library of Estonia (ERB)",
        "CC0",
        "https://data.digar.ee/",
    ),
    (
        "National Library of France (BnF)",
        "Licence Ouverte",
        "https://www.bnf.fr/fr/les-donnees-de-la-bnf",
    ),
    (
        "LIBRIS (National Library of Sweden)",
        "CC0",
        "https://libris.kb.se/",
    ),
    (
        "National Library of Poland (BN)",
        "CC0",
        "https://data.bn.org.pl/",
    ),
    (
        "National Library of the Czech Republic (NKP) and union catalogue",
        "CC0",
        "https://aleph.nkp.cz/data/",
    ),
    (
        "National Library of Korea (NLK)",
        "KOGL type 1",
        "https://lod.nl.go.kr/",
    ),
    (
        "National Library of Finland (Fennica)",
        "CC0",
        "https://data.nationallibrary.fi/",
    ),
    (
        "British National Bibliography (BNB)",
        "CC0",
        "https://bl.iro.bl.uk/server/api/core/items/d194ffaf-4d53-4313-b6f2-25a97f92e99f",
    ),
    (
        "National Library of Spain (BNE)",
        "CC0",
        "https://www.bne.es/es/catalogos/datos-enlazados",
    ),
    (
        "CiNii Books (NII)",
        "CC BY 4.0",
        "https://ci.nii.ac.jp/books/",
    ),
    (
        "National Library of Latvia (LNB)",
        "CC0",
        "https://dati.lnb.lv/",
    ),
    (
        "National Library of Portugal (BNP)",
        "CC0",
        "https://opendata.bnportugal.gov.pt/",
    ),
    (
        "Library of Congress",
        "Public domain",
        "https://www.loc.gov/cds/products/MDSConnect-books_all.html",
    ),
    (
        "National Central Library Taiwan (NCL)",
        "Open Government Data License 1.0",
        "https://data.gov.tw/dataset/6730",
    ),
    (
        "KB, National Library of the Netherlands (NBT)",
        "ODC-By 1.0",
        "https://data.bibliotheken.nl/id/dataset/nbt",
    ),
    (
        "B3Kat (Bavarian Library Network and KOBV)",
        "CC0",
        "https://www.bib-bvb.de/web/b3kat/open-data",
    ),
    (
        "K10plus (GBV and SWB library networks)",
        "CC0",
        "https://wiki.k10plus.de/display/K10PLUS/Open+Data",
    ),
    (
        "National Diet Library (NDL)",
        "NDL Public Data License 1.0",
        "https://www.ndl.go.jp/en/use/open_data/",
    ),
    (
        "Bibliothèque et Archives nationales du Québec (BAnQ)",
        "CC BY 4.0",
        "https://www.donneesquebec.ca/recherche/dataset/documents_publies_quebec",
    ),
    (
        "Swiss Book (Swiss National Library)",
        "Open use",
        "https://opendata.swiss/en/dataset/swiss-book-2001",
    ),
    (
        "Austrian National Library (ÖNB Labs)",
        "CC0",
        "https://labs.onb.ac.at/en/dataset/catalogue/",
    ),
    (
        "Norwegian national bibliography (Nasjonalbiblioteket via Sikt)",
        "NLOD 2.0",
        "https://data.norge.no/en/datasets/d1da7028-d509-3478-86ad-ea65b2089993",
    ),
    ("Hungarian National Museum library", "CC0", "https://mnm.hu"),
    ("hbz (lobid)", "CC0", "https://lobid.org/resources"),
    (
        "Harvard Library",
        "CC0",
        "https://library.harvard.edu/services-tools/harvard-library-apis-datasets",
    ),
    (
        "Yale University Library",
        "CC0, WorldCat records of OCLC: ODC-By 1.0",
        "https://metadata.library.yale.edu/",
    ),
    (
        "Columbia University Libraries",
        "CC0",
        "https://lito.cul.columbia.edu/extracts/ColumbiaLibraryCatalog/",
    ),
    (
        "Princeton University Library",
        "CC0",
        "https://library.princeton.edu",
    ),
    (
        "University of Michigan Library",
        "CC0",
        "https://www.lib.umich.edu",
    ),
    (
        "HathiTrust",
        "CC0 for its own records",
        "https://www.hathitrust.org/",
    ),
    (
        "Seattle Public Library",
        "Public domain",
        "https://data.seattle.gov",
    ),
    ("DOAB open access books", "CC0", "https://www.doabooks.org"),
    ("Inventaire", "CC0", "https://inventaire.io/"),
    (
        "Universidade Federal de Goiás",
        "CC BY",
        "https://dados.ufg.br/dataset/8b2fe084-c02d-4af2-8ae8-a65eafb83b29",
    ),
    (
        "National Central Library and union catalogue Taiwan",
        "Open Government Data License 1.0",
        "https://data.gov.tw/dataset/7502",
    ),
    (
        "Polish ISBN agency (e-ISBN)",
        "Open data (dane.gov.pl)",
        "https://e-isbn.pl",
    ),
    (
        "Biblioteche di Roma (Roma Capitale)",
        "CC BY",
        "https://dati.comune.roma.it/catalog/dataset/d879",
    ),
    (
        "Eudoxus university textbooks (ΕΔΥΤΕ)",
        "CC BY 4.0",
        "https://data.gov.gr/dataset/books-eudoxus",
    ),
    (
        "Drama Public Library",
        "CC BY 4.0",
        "https://data.gov.gr/dataset/katalogos-tekmirion-dramalibrary",
    ),
    (
        "Kilkis Public Library",
        "CC BY 4.0",
        "https://data.gov.gr/dataset/katalogos-tekmirion-vivliothikis",
    ),
    (
        "Pyrgos Public Library",
        "CC BY 4.0",
        "https://data.gov.gr/dataset/vivliografikos-katalogos-dimosias-kentrikis-vivliothikis-pyrgoy",
    ),
    (
        "Molaoi Public Library",
        "CC BY 4.0",
        "https://data.gov.gr/dataset/katalogos-tekmirion-dimosias-roymaneioy-vivliothikis-molaon",
    ),
    (
        "Areopoli Public Library",
        "CC BY 4.0",
        "https://data.gov.gr/dataset/katalogos-tekmirion-dimosias-vivliothikis-areopolis",
    ),
    (
        "Special libraries of Madrid (Ayuntamiento de Madrid)",
        "CC BY 4.0",
        "https://datos.madrid.es/dataset/300493-0-biblioteca-especializada-catalog",
    ),
    (
        "Generalitat de Catalunya. Entitat Autònoma del Diari Oficial i de Publicacions",
        "Llicència oberta d'ús d'informació - Catalunya, data last updated on 1 and 2 December 2026",
        "https://analisi.transparenciacatalunya.cat/d/38wg-dg8h",
    ),
    (
        "Latvian union catalogue (Kultūras informācijas sistēmu centrs)",
        "CC0",
        "https://data.gov.lv/dati/dataset/vienota-biblioteku-kopkataloga-atvertie-bibliografiskie-dati",
    ),
    (
        "Libraries of Piedmont (Polo SBN TO0, Regione Piemonte)",
        "CC BY 4.0",
        "https://www.dati.gov.it/node/view-dataset/dataset?id=be683951-d9ba-4420-9d28-2d890d745e8b",
    ),
    (
        "A Catalogue of Books Printed in Hong Kong (Hong Kong Public Libraries)",
        "Terms of DATA.GOV.HK, owned by the Government of the Hong Kong Special Administrative Region",
        "https://data.gov.hk/en-data/dataset/hk-lcsd-lib-lib-bro",
    ),
    (
        "Bibliothèques de Montréal (Ville de Montréal)",
        "CC BY 4.0",
        "https://donnees.montreal.ca/dataset/catalogue-bibliotheques",
    ),
    (
        "Crossref",
        "Facts, no rights claimed",
        "https://www.crossref.org/documentation/retrieve-metadata/",
    ),
    (
        "Melinda, union catalogue of Finland (National Library of Finland)",
        "CC0",
        "https://www.kiwi.fi/spaces/Datacatalog/pages/86977151/Melinda",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readme_lists_every_source() {
        let readme = include_str!("../../../README.md");
        let is_missing = |address: &&str| !readme.contains(&format!("\"{address}\""));
        let addresses = SOURCES.iter().map(|(_, _, address)| *address);
        assert_eq!(addresses.filter(is_missing).collect::<Vec<_>>(), [""; 0]);
    }
}
