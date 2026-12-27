#!/usr/bin/env node
// Cross-platform portable packager for AutoScape via AutoPacs.

import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const defaultOs = process.platform === "win32" ? "windows" : "linux";
const defaultArch = process.arch === "arm64" ? "aarch64" : process.arch === "x64" ? "x86_64" : process.arch;
const defaultReleaseNotes =
  "AutoScape v0.1.1（Windows x64 + Linux arm64 双端原生版）：支持页内划词浮层与高亮回放、录制器 TS/Auto 导出、DevTools 网络瀑布流与状态回溯、标签页分组拖拽排序及 WebDoc 离线剪藏媒体渲染。";

const windowsRuntimeRequirements = [
  { id: "windows-webview2", name: "Microsoft Edge WebView2 Runtime (Evergreen)" },
  { id: "windows-vc-runtime-x64", name: "Microsoft Visual C++ 2015-2022 Redistributable (x64)" },
];

async function main() {
  const { values } = parseArgs({
    options: {
      "output-dir": { type: "string" },
      commit: { type: "string" },
      tag: { type: "string" },
      version: { type: "string" },
      os: { type: "string" },
      arch: { type: "string" },
      exe: { type: "string" },
      "resources-dir": { type: "string" },
      packager: { type: "string" },
      "pacs-root": { type: "string" },
      products: { type: "string" },
      approvals: { type: "string" },
      "patch-from-dir": { type: "string" },
      "release-notes": { type: "string" },
    },
  });

  const outputDir = values["output-dir"];
  const commit = values.commit;
  const tag = values.tag;
  const osName = values.os || defaultOs;
  const arch = values.arch || defaultArch;
  const pacsRoot = resolve(values["pacs-root"] || join(repoRoot, "..", "auto-pacs"));

  if (!outputDir) throw new Error("--output-dir is required");
  if (!commit || !/^[0-9a-f]{40}$/u.test(commit)) throw new Error("--commit must be 40 lowercase hex chars");
  if (!tag) throw new Error("--tag is required");

  const { loadAppPacAtom } = await import(pathToFileURL(join(pacsRoot, "scripts", "atom-metadata.mjs")).href);
  const { packagePayload, verifyPayload } = await import(pathToFileURL(join(pacsRoot, "scripts", "package-payload.mjs")).href);

  const ext = osName === "windows" ? ".exe" : "";
  const entryName = `auto-scape${ext}`;
  const exePath = resolve(values.exe || join(repoRoot, "target", "release", entryName));
  if (!existsSync(exePath)) {
    throw new Error(`missing executable: ${exePath}`);
  }

  const stage = mkdtempSync(join(tmpdir(), "auto-scape-pkg-"));
  try {
    const inputDir = join(stage, "input");
    mkdirSync(inputDir, { recursive: true });

    const stagedExe = join(inputDir, entryName);
    cpSync(exePath, stagedExe);
    if (osName !== "windows") {
      try {
        chmodSync(stagedExe, 0o755);
      } catch {}
    }

    if (values["resources-dir"]) {
      const resSrc = resolve(values["resources-dir"]);
      if (!existsSync(resSrc)) throw new Error(`missing resources-dir: ${resSrc}`);
      const resDst = join(inputDir, "resources");
      cpSync(resSrc, resDst, { recursive: true });
      rmSync(join(resDst, "release-manifest.json"), { force: true });
    }

    const pacPath = join(repoRoot, "pac.at");
    const pacRaw = readFileSync(pacPath, "utf8");
    const verMatch = /version:\s*"([^"]+)"/u.exec(pacRaw);
    const effectiveVersion = values.version || verMatch?.[1] || "0.1.1";
    const effectivePac = join(stage, "pac.at");
    writeFileSync(
      effectivePac,
      pacRaw.replace(/version:\s*"[^"]+"/u, `version: "${effectiveVersion}"`),
      "utf8",
    );

    const runtimeRequirements = osName === "windows" ? windowsRuntimeRequirements : [];
    const releaseNotes = values["release-notes"] ?? defaultReleaseNotes;
    const metadata = loadAppPacAtom(effectivePac, {
      os: osName,
      arch,
      source_commit: commit,
      tag,
      entrypoint: entryName,
      repository_url: "https://github.com/auto-stack/auto-scape",
      runtime_requirements: runtimeRequirements,
      release_notes: releaseNotes,
    });
    const metadataPath = join(stage, "metadata.json");
    writeFileSync(metadataPath, JSON.stringify(metadata, null, 2), "utf8");

    const packager = values.packager || process.env.PACS_PACKAGER;
    const products = values.products || join(pacsRoot, "catalog", "products.at");
    const approvals = values.approvals || join(pacsRoot, "catalog", "approved-repositories.json");

    const res = packagePayload({
      inputDir,
      metadata: metadataPath,
      outputDir,
      emitFilemap: true,
      patchFromDir: values["patch-from-dir"],
      products,
      approvals,
      packager,
    });

    const absOut = resolve(outputDir);
    const verified = verifyPayload({
      metadata: metadataPath,
      outputDir: absOut,
      products,
      approvals,
      packager,
    });
    if (!verified.verified) {
      throw new Error("packagePayload verify-only failed");
    }

    const bareArtifactPath = join(absOut, "artifact.json");
    const artifactRaw = readFileSync(bareArtifactPath, "utf8");
    const uniqueArtifactName = `${res.zip}.artifact.json`;
    writeFileSync(join(absOut, uniqueArtifactName), artifactRaw, "utf8");
    rmSync(bareArtifactPath, { force: true });

    process.stdout.write(
      `${JSON.stringify({ ...res, artifact_asset: uniqueArtifactName, sha256: verified.sha256, bytes: verified.bytes, verified: verified.verified }, null, 2)}\n`,
    );
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}

main().catch((err) => {
  process.stderr.write(`package-portable failed: ${err.message}\n`);
  process.exitCode = 1;
});
