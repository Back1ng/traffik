import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

// Collect the license files shipped with the locked crate versions. Use paths
// only for reading, so the result contains no developer home directory names.
export function writeNotices(targets, destination) {
  const packages = new Map();
  for (const target of targets) {
    const metadata = execFileSync("cargo", [
      "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
    ], { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 });
    for (const entry of JSON.parse(metadata).packages) {
      if (entry.source) packages.set(entry.id, entry);
    }
  }

  const lines = ["Traffik — third-party Rust packages and build tools", ""];
  const documents = new Map();
  for (const id of [...packages.keys()].sort()) {
    const entry = packages.get(id);
    const folder = dirname(entry.manifest_path);
    const files = readdirSync(folder, { withFileTypes: true })
      .filter(file => file.isFile() && /^(licen[sc]e|notice|copyright|copying)/i.test(file.name))
      .map(file => file.name)
      .sort();
    const name = entry.name + " " + entry.version;
    lines.push(name + " — " + (entry.license || "see source"));
    lines.push("https://crates.io/crates/" + entry.name + "/" + entry.version);
    if (entry.repository) lines.push(entry.repository);
    lines.push("");

    for (const file of files) {
      const contents = readFileSync(join(folder, file), "utf8").trim();
      if (!documents.has(contents)) documents.set(contents, []);
      documents.get(contents).push(name + " (" + file + ")");
    }
  }

  for (const [contents, owners] of documents) {
    lines.push("-".repeat(72), ...owners, "", contents, "");
  }
  writeFileSync(destination, lines.join("\n"));
}
