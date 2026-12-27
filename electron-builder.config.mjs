// How electron-builder wraps the app that scripts/package.ts lays out, which
// has no Electron in it: the installer, disk image, archive and AppImage, and
// the feeds that name them. The app's ID and those feeds are the Electron app's
// that came before, so its installs update to this one and its installer
// replaces them.
/** @satisfies {import("electron-builder").Configuration} */
export default {
  appId: "com.multibots",
  productName: "Multibot",
  artifactName: "multibot-${version}-${os}-${arch}.${ext}",
  extraMetadata: {
    name: "multibot",
    version: process.env.MULTIBOT_VERSION || "0.0.0",
  },
  // It asks for one all the same.
  electronVersion: "45.2.1",
  npmRebuild: false,
  publish: {
    provider: "generic",
    url: "https://downloads.wrkrsh.com/multibot/updates",
  },
  mac: {
    icon: "icon.icns",
    target: ["zip", "dmg"],
  },
  // Updates come as the archive.
  dmg: { writeUpdateInfo: false },
  win: {
    icon: "icon.ico",
    target: ["nsis"],
    ...(process.env.MULTIBOT_WINDOWS_SIGN && {
      signtoolOptions: {
        sign: process.env.MULTIBOT_WINDOWS_SIGN,
        publisherName: process.env.AZURE_SIGNING_PUBLISHER,
        signingHashAlgorithms: ["sha256"],
      },
    }),
  },
  // Each user installs it for themselves, which needs no elevation.
  nsis: { packElevateHelper: false },
  linux: {
    icon: "icon.png",
    executableName: "multibot",
    executableArgs: [],
    target: ["AppImage"],
    category: "Utility",
    desktop: { entry: { StartupWMClass: "com.multibots" } },
  },
};
