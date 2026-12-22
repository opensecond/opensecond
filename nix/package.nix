# One binary of the workspace, built from this checkout with the toolchain rust-toolchain.toml
# names. flake.nix calls it once for each of `opensecond`, `opensecond-server` and `opensecond-runner`.
{
  lib,
  rustPlatform,
  pkg-config,
  aws-lc,
  sqlite,
  src,
  version,
  cargoPackage,
  bin,
  description,
}:

rustPlatform.buildRustPackage {
  pname = bin;
  inherit src version;

  cargoLock = {
    lockFile = ../Cargo.lock;
    # Cargo.lock pins each git dependency to a commit, so they're fetched by that commit and a
    # new one needs no hash here.
    allowBuiltinFetchGit = true;
  };

  cargoBuildFlags = [
    "--package"
    cargoPackage
    "--bin"
    bin
  ];

  # nixpkgs' cargo hook links system libraries in place of the copies crates bundle: AWS-LC for
  # the server's TLS (AWS_LC_SYS_USE_SYSTEM) and SQLite for the server's and the runner's
  # databases. The command line uses neither.
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [
    aws-lc
    sqlite
  ];

  # CI runs the workspace's tests on every change; some of them start servers and runners, which
  # the build sandbox has no network for.
  doCheck = false;

  meta = {
    inherit description;
    homepage = "https://opensecond.ai";
    license = {
      fullName = "PolyForm Noncommercial License 1.0.0";
      spdxId = "PolyForm-Noncommercial-1.0.0";
      url = "https://polyformproject.org/licenses/noncommercial/1.0.0";
      free = false;
      redistributable = true;
    };
    mainProgram = bin;
    platforms = lib.platforms.linux ++ lib.platforms.darwin;
  };
}
