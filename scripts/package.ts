import { $ } from "bun";
import {
  cpSync,
  mkdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";

// Packages the app for this computer's platform into dist, as releases have
// it: builds app/, lays out what an install has, and has electron-builder
// wrap that (../electron-builder.config.mjs). `--sign` signs it, and has
// Apple notarize a Mac's; .github/workflows/multibots-release.yml in the
// monorepo sets what that needs. MULTIBOT_VERSION stamps the version, 0.0.0
// without.

const root = join(import.meta.dir, "..");
const app = join(root, "app");
const dist = join(root, "dist");
const signed = process.argv.includes("--sign");
const version = process.env.MULTIBOT_VERSION || "0.0.0";
const { platform } = process;

const target = {
  darwin: "aarch64-apple-darwin",
  linux: "x86_64-unknown-linux-gnu",
  win32: "x86_64-pc-windows-msvc",
}[platform as string];
if (!target) throw new Error(`Multibot has no app for ${platform}.`);
// The oldest system the app runs on, macOS by its kernel's version, as the
// Electron app that updates to this one compares them.
const oldest = { darwin: "22.0.0", win32: "10.0.17763" }[platform as string];

const env: Record<string, string> = {
  ...(process.env as Record<string, string>),
  MULTIBOT_VERSION: version,
};
if (signed) env.MULTIBOT_RELEASE = "1";
if (platform === "darwin") env.MACOSX_DEPLOYMENT_TARGET = "13.0";
// Not every Windows has the C++ runtime to load.
if (platform === "win32")
  env.RUSTFLAGS = `${env.RUSTFLAGS ?? ""} -Ctarget-feature=+crt-static`.trim();

const targets = process.env.CARGO_TARGET_DIR || join(app, "target");
await $`cargo build --release --locked --target ${target} --target-dir ${targets}`
  .cwd(app)
  .env(env);
const built = join(
  targets,
  target,
  "release",
  platform === "win32" ? "multibot.exe" : "multibot",
);

rmSync(dist, { force: true, recursive: true });

const wrap = async (folder: string, ...options: string[]) => {
  await $`node node_modules/electron-builder/cli.js --prepackaged ${folder} --config electron-builder.config.mjs --publish never ${options}`
    .cwd(root)
    .env({ ...env, CSC_IDENTITY_AUTO_DISCOVERY: "false" });
  if (!oldest) return;
  const channel = /-([a-z]+)/.exec(version)?.[1] ?? "latest";
  const feed = join(
    dist,
    `${channel}${platform === "darwin" ? "-mac" : ""}.yml`,
  );
  writeFileSync(
    feed,
    `${readFileSync(feed, "utf8")}minimumSystemVersion: ${oldest}\n`,
  );
};

if (platform === "win32") {
  const folder = join(dist, "win-unpacked");
  mkdirSync(folder, { recursive: true });
  cpSync(built, join(folder, "Multibot.exe"));
  if (signed) {
    const { sign } = (await import(env.MULTIBOT_WINDOWS_SIGN!)) as {
      sign: (file: { path: string }) => Promise<void>;
    };
    await sign({ path: join(folder, "Multibot.exe") });
  }
  await wrap(folder, "--win", "--x64");
} else if (platform === "linux") {
  const folder = join(dist, "linux-unpacked");
  // What X11 desktops type through, which one on Wayland may lack. The rest
  // every desktop has.
  const libraries = join(folder, "usr/lib");
  mkdirSync(libraries, { recursive: true });
  cpSync(built, join(folder, "multibot"));
  const linked = await $`ldd ${built}`.text();
  for (const name of [
    "libxkbcommon.so.0",
    "libxkbcommon-x11.so.0",
    "libxcb-xkb.so.1",
  ]) {
    const path = linked
      .split("\n")
      .find((line) => line.trim().startsWith(`${name} => `))
      ?.split(" => ")[1]
      ?.split(" ")[0];
    if (!path) throw new Error(`The app doesn't link ${name}.`);
    cpSync(path, join(libraries, name), { dereference: true });
  }
  await wrap(folder, "--linux", "--x64");
} else {
  const bundle = join(dist, "mac-arm64/Multibot.app");
  const contents = join(bundle, "Contents");
  const resources = join(contents, "Resources");
  mkdirSync(join(contents, "MacOS"), { recursive: true });
  mkdirSync(join(contents, "Frameworks"));
  mkdirSync(resources);
  cpSync(built, join(contents, "MacOS/Multibot"));
  cpSync(join(root, "build/icon.icns"), join(resources, "icon.icns"));
  // The icon as macOS 26 draws it.
  const drawn = join(dist, "icon");
  mkdirSync(drawn);
  await $`xcrun actool ${join(root, "build/icon.icon")} --compile ${drawn} --app-icon icon --output-partial-info-plist ${join(drawn, "icon.plist")} --platform macosx --target-device mac --minimum-deployment-target 13.0`;
  cpSync(join(drawn, "Assets.car"), join(resources, "Assets.car"));
  rmSync(drawn, { recursive: true });
  // The Electron app's updater puts this app in its place, then opens it with
  // the tool it had there itself. Gone once nobody has that app. Frameworks
  // holds only code, or links.
  const squirrel = join(resources, "squirrel");
  mkdirSync(join(squirrel, "Resources"), { recursive: true });
  mkdirSync(join(squirrel, "Versions"));
  writeFileSync(
    join(squirrel, "Resources/ShipIt"),
    '#!/bin/sh\nexec /usr/bin/open "$2"\n',
    { mode: 0o755 },
  );
  for (const name of ["A", "Current"])
    symlinkSync("..", join(squirrel, "Versions", name));
  symlinkSync(
    "../Resources/squirrel",
    join(contents, "Frameworks/Squirrel.framework"),
  );
  const info = join(contents, "Info.plist");
  cpSync(join(app, "package/Info.plist"), info);
  for (const key of ["CFBundleShortVersionString", "CFBundleVersion"])
    await $`plutil -replace ${key} -string ${version} ${info}`;

  const identity = signed
    ? [
        ...["--sign", env.APPLE_SIGNING_IDENTITY!],
        ...["--keychain", env.APPLE_SIGNING_KEYCHAIN!],
        ...["--options", "runtime", "--timestamp"],
      ]
    : ["--sign", "-"];
  await $`codesign --force ${identity} --entitlements ${join(app, "package/entitlements.plist")} ${bundle}`;
  await $`codesign --verify --deep --strict ${bundle}`;
  if (signed) {
    // The app itself has the ticket, as updates bring it without the image.
    const archive = join(dist, "notarize.zip");
    await $`ditto -c -k --keepParent ${bundle} ${archive}`;
    await $`xcrun notarytool submit ${archive} --wait --key ${env.APPLE_API_KEY_PATH!} --key-id ${env.APPLE_API_KEY_ID!} --issuer ${env.APPLE_API_ISSUER!}`;
    rmSync(archive);
    await $`xcrun stapler staple ${bundle}`;
  }
  await wrap(bundle, "--mac", "--arm64");
}
