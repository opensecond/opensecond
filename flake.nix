{
  description = "OpenSecond: the personal assistant you run yourself (server, runner and CLI)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # The exact toolchain rust-toolchain.toml pins, which nixpkgs' own rustc may not have yet.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      inherit (nixpkgs) lib;

      # nixpkgs-unstable no longer builds for x86_64-darwin.
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f (pkgsFor system));
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
          config.allowUnfreePredicate =
            pkg:
            builtins.elem (lib.getName pkg) [
              "opensecond"
              "opensecond-server"
              "opensecond-runner"
            ];
        };

      toolchainFor = pkgs: pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;

      # Only what the Rust build reads, so a change to the apps, the site or the docs doesn't
      # rebuild anything. apps/hands, plugins/* and xtask are workspace members; apps/hands reads
      # the extension's manifest.
      src = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./.cargo
          ./crates
          ./plugins
          ./xtask
          ./apps/hands
          ./apps/extension/manifest.json
        ];
      };

      version =
        let
          workspace = (lib.importTOML ./Cargo.toml).workspace.package.version;
          date = lib.substring 0 8 (self.lastModifiedDate or "19700101");
        in
        "${workspace}-unstable-${date}";

      packagesFor =
        pkgs:
        let
          toolchain = toolchainFor pkgs;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = toolchain;
            rustc = toolchain;
          };
          build =
            args:
            pkgs.callPackage ./nix/package.nix (
              {
                inherit rustPlatform src version;
              }
              // args
            );
        in
        rec {
          opensecond = build {
            cargoPackage = "opensecond-cli";
            bin = "opensecond";
            description = "The OpenSecond command line: sign in to a hut, ask your ember and follow tasks from a terminal";
          };
          opensecond-server = build {
            cargoPackage = "opensecond-server";
            bin = "opensecond-server";
            description = "The OpenSecond server (your hut): the HTTP/SSE API the OpenSecond apps talk to";
          };
          opensecond-runner = build {
            cargoPackage = "opensecond-runner";
            bin = "opensecond-runner";
            description = "The OpenSecond runner: runs coding-agent sessions on a machine for an OpenSecond server";
          };
          default = opensecond-server;
        };
    in
    {
      packages = forAllSystems packagesFor;

      overlays.default = final: _prev: {
        inherit (packagesFor final) opensecond opensecond-server opensecond-runner;
      };

      nixosModules = {
        opensecond = import ./nix/nixos-module.nix { inherit self; };
        default = self.nixosModules.opensecond;
      };

      homeManagerModules = {
        opensecond = import ./nix/home-manager-module.nix { inherit self; };
        default = self.homeManagerModules.opensecond;
      };

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = [
            (toolchainFor pkgs)
            pkgs.nodejs_22
            pkgs.pnpm
          ];
        };
      });

      formatter = forAllSystems (pkgs: pkgs.nixfmt);

      checks = lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (
        system:
        let
          pkgs = pkgsFor system;
          # Both services, evaluated as a NixOS system: a wrong option or unit fails here.
          eval = lib.nixosSystem {
            inherit system;
            modules = [
              self.nixosModules.default
              {
                boot.loader.grub.enable = false;
                fileSystems."/" = {
                  device = "none";
                  fsType = "tmpfs";
                };
                system.stateVersion = "26.05";
                services.opensecond = {
                  enable = true;
                  bind = "0.0.0.0";
                  openFirewall = true;
                };
                services.opensecond-runner = {
                  enable = true;
                  server = "http://127.0.0.1:18990";
                };
              }
            ];
          };
        in
        {
          # The units' text, without building the packages they name.
          nixos-module = pkgs.writeText "opensecond-units" (
            builtins.unsafeDiscardStringContext ''
              ${eval.config.systemd.units."opensecond.service".text}
              ${eval.config.systemd.units."opensecond-runner.service".text}
            ''
          );
        }
      );
    };
}
