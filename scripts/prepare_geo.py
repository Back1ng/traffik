"""Build the offline country index from a verified DB-IP Country Lite CSV."""

import argparse
import gzip
import hashlib
import ipaddress
import re
import urllib.request
from pathlib import Path


DATA_DIR = Path(__file__).resolve().parents[1] / "data"


def compact_ranges(rows):
    previous_group = None
    previous_end = None
    expected_start = 0
    version = 4

    for row in rows:
        start_text, end_text, country = row.split(",")
        start = ipaddress.ip_address(start_text)
        end = ipaddress.ip_address(end_text)

        if start.version == 6 and version == 4:
            if expected_start != 2**32:
                raise ValueError("Incomplete IPv4 coverage")
            yield previous_end, previous_group
            previous_group = None
            version = 6
            expected_start = 0

        if start.version != version or end.version != version:
            raise ValueError(f"Unexpected address family in {row}")
        if int(start) != expected_start or end < start:
            raise ValueError(f"Overlapping, missing or unsorted addresses in {row}")
        if not re.fullmatch("[A-Z]{2}", country):
            raise ValueError(f"Invalid country in {row}")

        group = country if country in ("RU", "ZZ") else "OTHER"
        if previous_group is not None and group != previous_group:
            yield previous_end, previous_group

        previous_group = group
        previous_end = end
        expected_start = int(end) + 1

    if version != 6 or expected_start != 2**128:
        raise ValueError("Incomplete IPv6 coverage")
    yield previous_end, previous_group


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("month", help="DB-IP edition, YYYY-MM")
    parser.add_argument("sha1", help="SHA1 of the uncompressed CSV published by DB-IP")
    parser.add_argument("--file", type=Path, help="Use a previously downloaded .csv.gz")
    arguments = parser.parse_args()
    if not re.fullmatch(r"\d{4}-(0[1-9]|1[0-2])", arguments.month):
        parser.error("Expected YYYY-MM")

    if arguments.file:
        archive = arguments.file.read_bytes()
    else:
        url = f"https://download.db-ip.com/free/dbip-country-lite-{arguments.month}.csv.gz"
        with urllib.request.urlopen(url, timeout=90) as response:
            archive = response.read()

    source = gzip.decompress(archive)
    if hashlib.sha1(source).hexdigest() != arguments.sha1.lower():
        raise ValueError("CSV checksum mismatch, existing data left unchanged")

    rows = source.decode("ascii").splitlines()
    ranges = [f"{end},{group}\n" for end, group in compact_ranges(rows)]
    DATA_DIR.mkdir(exist_ok=True)
    data = "".join(ranges).encode("ascii")
    (DATA_DIR / "countries.csv.gz").write_bytes(gzip.compress(data, mtime=0))
    (DATA_DIR / "edition.txt").write_text(arguments.month + "\n", encoding="ascii")
    print(f"{len(rows):,} source ranges -> {len(ranges):,} ranges for Traffik")


if __name__ == "__main__":
    main()
