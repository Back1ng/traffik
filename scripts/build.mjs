import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { writeNotices } from "./notices.mjs";

const universal = process.argv.includes("--universal");
const platform = process.platform;
const bundle = { darwin: "app", win32: "nsis", linux: "deb" }[platform];
if (!bundle || (universal && platform !== "darwin")) {
  throw new Error("Select a supported host. --universal is only available on macOS.");
}

const host = execFileSync("rustc", ["-vV"], { encoding: "utf8" }).match(/^host: (.+)$/m)[1].trim();
const targets = universal ? ["x86_64-apple-darwin", "aarch64-apple-darwin"] : [host];
const bundleTarget = universal ? "universal-apple-darwin" : host;
const extension = platform === "win32" ? ".exe" : "";
const helper = "traffik-meter";
const sidecar = target => join("src-tauri", "binaries", `${helper}-${target}${extension}`);

function run(program, args) {
  execFileSync(program, args, { stdio: "inherit" });
}

mkdirSync("dist", { recursive: true });
mkdirSync("src-tauri/binaries", { recursive: true });
for (const target of targets) {
  run("cargo", ["build", "--locked", "--release", "-p", helper, "--target", target]);
  const executable = join("target", target, "release", helper + extension);
  // Check the actual release binary. The test harness can link different
  // Windows libraries, and CI normally has no Npcap driver to run the meter.
  if (platform === "win32" && /vertdll\.dll\0/i.test(readFileSync(executable, "latin1"))) {
    throw new Error("traffik-meter links to the enclave runtime vertdll.dll. Check meter/build.rs.");
  }
  copyFileSync(executable, sidecar(target));
}
if (universal) {
  run("lipo", ["-create", ...targets.map(sidecar), "-output", sidecar(bundleTarget)]);
}
writeNotices(targets, "src-tauri/binaries/THIRD-PARTY-NOTICES.txt");

// Keep cargo check/test usable on a clean checkout: only a distributable
// build needs the platform-specific external executable and bundle resources.
const config = {
  bundle: {
    externalBin: [`binaries/${helper}`],
    resources: {
      "../LICENSE": "LICENSE.txt",
      "../data/ATTRIBUTION.md": "ATTRIBUTION.md",
      "../data/edition.txt": "edition.txt",
      "binaries/THIRD-PARTY-NOTICES.txt": "THIRD-PARTY-NOTICES.txt",
    },
  },
};
if (platform === "darwin" && !process.env.APPLE_SIGNING_IDENTITY) {
  config.bundle.macOS = { signingIdentity: "-" };
}
if (platform === "win32") {
  config.bundle.resources["../data/webview2/LICENSE.txt"] = "WebView2-LICENSE.txt";
  config.bundle.resources["../data/webview2/NOTICE.txt"] = "WebView2-NOTICE.txt";
}

run(process.execPath, [
  "node_modules/@tauri-apps/cli/tauri.js", "build", "--ci",
  "--target", bundleTarget, "--bundles", bundle,
  "--config", JSON.stringify(config), "--", "--locked",
]);

const directory = join("target", bundleTarget, "release", "bundle");
if (platform === "darwin") {
  const app = join(directory, "macos", "Traffik.app");
  run("codesign", ["--verify", "--deep", "--strict", app]);
  run("ditto", [app, "dist/Traffik.app"]);
  run("ditto", ["-c", "-k", "--keepParent", app, `dist/Traffik-macOS-${universal ? "universal" : process.arch}.zip`]);
} else {
  const output = join(directory, bundle);
  const suffix = platform === "win32" ? ".exe" : ".deb";
  const installer = readdirSync(output).find(filename => filename.endsWith(suffix));
  if (!installer) throw new Error("The installer was not created.");
  copyFileSync(join(output, installer), join("dist", installer));
}
