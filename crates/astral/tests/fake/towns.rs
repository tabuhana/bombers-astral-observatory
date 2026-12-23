//! A few towns, the way GeoNames writes them down.

use std::io::{Cursor, Write};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub const TOWNS: [&str; 9] = [
    "1|Tokyo|Tokyo|Tokio,東京|35.6895|139.6917|PPLC|JP|40|9733276|Asia/Tokyo",
    "2|Paris|Paris|Parigi|48.8534|2.3488|PPLC|FR|11|2138551|Europe/Paris",
    "3|Paris|Paris||33.6609|-95.5555|PPLA2|US|TX|24782|America/Chicago",
    "4|York|York|Eboracum|53.9576|-1.0827|PPLA2|GB|ENG|153717|Europe/London",
    "5|New York City|New York City|New York,Nueva York|40.7143|-74.006|PPL|US|NY|8804190|America/New_York",
    "6|Renton|Renton||47.4829|-122.2171|PPL|US|WA|106785|America/Los_Angeles",
    "7|Kent|Kent||47.3809|-122.2348|PPL|US|WA|126952|America/Los_Angeles",
    "8|Downtown Renton|Downtown Renton||47.4801|-122.2101|PPLX|US|WA|5000|America/Los_Angeles",
    "9|Zürich|Zurich|Zurigo|47.3667|8.55|PPLA|CH|ZH|402762|Europe/Zurich",
];

pub const REGIONS: &str = "JP.40\tTokyo\tTokyo\t1\n\
    FR.11\tÎle-de-France\tIle-de-France\t2\n\
    US.TX\tTexas\tTexas\t3\n\
    US.NY\tNew York\tNew York\t4\n\
    US.WA\tWashington\tWashington\t5\n\
    GB.ENG\tEngland\tEngland\t6\n\
    CH.ZH\tZurich\tZurich\t7\n";

pub const COUNTRIES: &str = "# ISO\tISO3\tISO-Numeric\tfips\tCountry\n\
    JP\tJPN\t392\tJA\tJapan\tTokyo\n\
    FR\tFRA\t250\tFR\tFrance\tParis\n\
    US\tUSA\t840\tUS\tUnited States\tWashington\n\
    CH\tCHE\t756\tSZ\tSwitzerland\tBern\n\
    GB\tGBR\t826\tUK\tUnited Kingdom\tLondon\n";

/// A small zip with far too much inside.
pub fn bomb() -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let how = SimpleFileOptions::default();
    zip.start_file("cities1000.txt", how).unwrap();
    zip.write_all(&vec![b' '; 5_000_000]).unwrap();
    zip.finish().unwrap().into_inner()
}

pub fn zipped(towns: &[&str]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let how = SimpleFileOptions::default();
    // Nothing should look at this one.
    zip.start_file("../astral.db", how).unwrap();
    zip.write_all(b"not a town").unwrap();
    zip.start_file("cities1000.txt", how).unwrap();
    for town in towns {
        let part: Vec<&str> = town.split('|').collect();
        let [
            number,
            name,
            plain,
            others,
            up,
            side,
            kind,
            country,
            region,
            people,
            zone,
        ] = part[..]
        else {
            panic!("{town}");
        };
        let line = [
            number,
            name,
            plain,
            others,
            up,
            side,
            "P",
            kind,
            country,
            "",
            region,
            "",
            "",
            "",
            people,
            "",
            "10",
            zone,
            "2026-01-01",
        ];
        writeln!(zip, "{}", line.join("\t")).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
