import ipaddress
import unittest

from scripts.prepare_geo import compact_ranges


class CompactRangesTest(unittest.TestCase):
    def test_combines_countries_and_preserves_unknowns_in_both_families(self):
        rows = [
            "0.0.0.0,0.0.0.1,ZZ",
            "0.0.0.2,0.0.0.9,KZ",
            "0.0.0.10,0.0.0.20,US",
            "0.0.0.21,255.255.255.255,RU",
            "::,::5,RU",
            "::6,::9,DE",
            "::a,ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff,ZZ",
        ]
        ranges = [(str(end), group) for end, group in compact_ranges(rows)]
        self.assertEqual(ranges, [
            ("0.0.0.1", "ZZ"),
            ("0.0.0.20", "OTHER"),
            ("255.255.255.255", "RU"),
            ("::5", "RU"),
            ("::9", "OTHER"),
            ("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff", "ZZ"),
        ])

    def test_each_address_family_must_be_complete(self):
        full_ipv4 = "0.0.0.0,255.255.255.255,RU"
        full_ipv6 = f"::,{ipaddress.IPv6Address(2**128 - 1)},US"
        for rows in [
            [],
            [full_ipv4],
            [full_ipv6],
            ["0.0.0.0,255.255.255.254,US", full_ipv6],
            [full_ipv4, "::,::2,RU"],
        ]:
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                list(compact_ranges(rows))

    def test_invalid_boundaries_and_country_codes_are_rejected(self):
        for row in [
            "0.0.0.3,255.255.255.255,RU",
            "0.0.0.1,255.255.255.255,RU",
            "0.0.0.2,0.0.0.1,RU",
            "0.0.0.2,255.255.255.255,ru",
            "0.0.0.2,::1,ZZ",
        ]:
            with self.subTest(row=row), self.assertRaises(ValueError):
                list(compact_ranges([
                    "0.0.0.0,0.0.0.1,ZZ",
                    row,
                    "::,ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff,US",
                ]))


if __name__ == "__main__":
    unittest.main()
