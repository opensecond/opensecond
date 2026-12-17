//! Curated open-core provider catalog and allow-listed regions/sizes for self-hosting.

use opensecond_api::provisioning::{
    ProvisionArchitecture, ProvisionProvider, ProvisionProviderCatalog, ProvisionProvidersResponse,
    ProvisionRegionOption, ProvisionSizeOption,
};
use opensecond_provisioner::providers::{digitalocean, hetzner};
use opensecond_provisioner::{MAX_USER_DATA_BYTES, OPEN_TCP_PORTS, spec};

/// Builds the static open-core self-hosting provider catalog (`GET /api/provisioning/providers`).
#[must_use]
pub(crate) fn provider_catalog() -> ProvisionProvidersResponse {
    ProvisionProvidersResponse {
        providers: vec![
            digitalocean_catalog(),
            hetzner_catalog(),
            generic_linux_catalog(),
        ],
        open_tcp_ports: OPEN_TCP_PORTS.to_vec(),
        max_user_data_bytes: MAX_USER_DATA_BYTES,
        supported_ssh_key_types: spec::SSH_KEY_TYPES
            .iter()
            .map(|item| (*item).to_owned())
            .collect(),
    }
}

fn region(id: &str, name: &str) -> ProvisionRegionOption {
    ProvisionRegionOption {
        id: id.to_owned(),
        name: name.to_owned(),
        available: true,
    }
}

fn digitalocean_catalog() -> ProvisionProviderCatalog {
    let regions = vec![
        region("nyc3", "New York 3"),
        region("sfo3", "San Francisco 3"),
        region("ams3", "Amsterdam 3"),
        region("fra1", "Frankfurt 1"),
        region("lon1", "London 1"),
        region("tor1", "Toronto 1"),
        region("sgp1", "Singapore 1"),
        region("blr1", "Bangalore 1"),
        region("syd1", "Sydney 1"),
    ];
    let all_regions: Vec<String> = regions.iter().map(|r| r.id.clone()).collect();
    let sizes = vec![
        ProvisionSizeOption {
            id: "s-1vcpu-2gb".to_owned(),
            name: "Basic 1 vCPU / 2 GiB (s-1vcpu-2gb)".to_owned(),
            vcpus: 1,
            memory_mb: 2048,
            disk_gb: 50,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "s-2vcpu-4gb".to_owned(),
            name: "Basic 2 vCPU / 4 GiB (s-2vcpu-4gb)".to_owned(),
            vcpus: 2,
            memory_mb: 4096,
            disk_gb: 80,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "s-4vcpu-8gb".to_owned(),
            name: "Basic 4 vCPU / 8 GiB (s-4vcpu-8gb)".to_owned(),
            vcpus: 4,
            memory_mb: 8192,
            disk_gb: 160,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "s-8vcpu-16gb".to_owned(),
            name: "Basic 8 vCPU / 16 GiB (s-8vcpu-16gb)".to_owned(),
            vcpus: 8,
            memory_mb: 16_384,
            disk_gb: 320,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions,
            available: true,
        },
    ];
    ProvisionProviderCatalog {
        provider: ProvisionProvider::DigitalOcean,
        display_name: "DigitalOcean".to_owned(),
        has_api: true,
        default_image: Some(digitalocean::DEFAULT_IMAGE.to_owned()),
        token_env_var: Some("DO_API_TOKEN".to_owned()),
        regions,
        sizes,
    }
}

fn hetzner_catalog() -> ProvisionProviderCatalog {
    let regions = vec![
        region("ash", "Ashburn, VA"),
        region("hil", "Hillsboro, OR"),
        region("fsn1", "Falkenstein, DE"),
        region("nbg1", "Nuremberg, DE"),
        region("hel1", "Helsinki, FI"),
        region("sin", "Singapore, SG"),
    ];
    let all_regions: Vec<String> = regions.iter().map(|r| r.id.clone()).collect();
    let eu_regions = vec!["fsn1".to_owned(), "nbg1".to_owned(), "hel1".to_owned()];
    let sizes = vec![
        ProvisionSizeOption {
            id: "cpx11".to_owned(),
            name: "CPX11 (2 vCPU / 2 GiB AMD)".to_owned(),
            vcpus: 2,
            memory_mb: 2048,
            disk_gb: 40,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "cpx21".to_owned(),
            name: "CPX21 (3 vCPU / 4 GiB AMD)".to_owned(),
            vcpus: 3,
            memory_mb: 4096,
            disk_gb: 80,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "cpx31".to_owned(),
            name: "CPX31 (4 vCPU / 8 GiB AMD)".to_owned(),
            vcpus: 4,
            memory_mb: 8192,
            disk_gb: 160,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "cpx41".to_owned(),
            name: "CPX41 (8 vCPU / 16 GiB AMD)".to_owned(),
            vcpus: 8,
            memory_mb: 16_384,
            disk_gb: 240,
            architecture: ProvisionArchitecture::X86_64,
            regions: all_regions,
            available: true,
        },
        ProvisionSizeOption {
            id: "cax11".to_owned(),
            name: "CAX11 (2 vCPU / 4 GiB Arm64)".to_owned(),
            vcpus: 2,
            memory_mb: 4096,
            disk_gb: 40,
            architecture: ProvisionArchitecture::Arm64,
            regions: eu_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "cax21".to_owned(),
            name: "CAX21 (4 vCPU / 8 GiB Arm64)".to_owned(),
            vcpus: 4,
            memory_mb: 8192,
            disk_gb: 80,
            architecture: ProvisionArchitecture::Arm64,
            regions: eu_regions.clone(),
            available: true,
        },
        ProvisionSizeOption {
            id: "cax31".to_owned(),
            name: "CAX31 (8 vCPU / 16 GiB Arm64)".to_owned(),
            vcpus: 8,
            memory_mb: 16_384,
            disk_gb: 160,
            architecture: ProvisionArchitecture::Arm64,
            regions: eu_regions,
            available: true,
        },
    ];
    ProvisionProviderCatalog {
        provider: ProvisionProvider::Hetzner,
        display_name: "Hetzner Cloud".to_owned(),
        has_api: true,
        default_image: Some(hetzner::DEFAULT_IMAGE.to_owned()),
        token_env_var: Some("HCLOUD_TOKEN".to_owned()),
        regions,
        sizes,
    }
}

fn generic_linux_catalog() -> ProvisionProviderCatalog {
    ProvisionProviderCatalog {
        provider: ProvisionProvider::GenericLinux,
        display_name: "Generic Linux".to_owned(),
        has_api: false,
        default_image: None,
        token_env_var: None,
        regions: Vec::new(),
        sizes: Vec::new(),
    }
}
