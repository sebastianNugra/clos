//! CPU identification.

use core::arch::x86_64::__cpuid;

/// CPU brand string, as reported by the processor.
#[derive(Clone, Copy)]
pub struct Brand {
    bytes: [u8; 48],
}

impl Brand {
    pub fn as_str(&self) -> &str {
        let end = self
            .bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(self.bytes.len());
        match core::str::from_utf8(&self.bytes[..end]) {
            Ok(name) if !name.trim().is_empty() => name.trim(),
            _ => "unknown x86_64 CPU",
        }
    }
}

pub fn brand() -> Brand {
    let mut bytes = [0; 48];
    if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
        for (leaf, chunk) in (0x8000_0002u32..).zip(bytes.chunks_exact_mut(16)) {
            let result = __cpuid(leaf);
            let registers = [result.eax, result.ebx, result.ecx, result.edx];
            for (register, target) in registers.iter().zip(chunk.chunks_exact_mut(4)) {
                target.copy_from_slice(&register.to_le_bytes());
            }
        }
    }
    Brand { bytes }
}

/// Whether the CPU has a local APIC.
pub fn has_apic() -> bool {
    __cpuid(1).edx & (1 << 9) != 0
}

/// Name of the hypervisor's CPUID signature, if CLOS runs in a virtual machine.
pub fn hypervisor() -> Option<&'static str> {
    if __cpuid(1).ecx & (1 << 31) == 0 {
        return None;
    }
    let leaf = __cpuid(0x4000_0000);
    let mut signature = [0; 12];
    signature[..4].copy_from_slice(&leaf.ebx.to_le_bytes());
    signature[4..8].copy_from_slice(&leaf.ecx.to_le_bytes());
    signature[8..].copy_from_slice(&leaf.edx.to_le_bytes());
    Some(match &signature {
        b"TCGTCGTCGTCG" => "QEMU (TCG)",
        b"KVMKVMKVM\0\0\0" => "KVM",
        b"Microsoft Hv" => "Hyper-V",
        b"VMwareVMware" => "VMware",
        b"VBoxVBoxVBox" => "VirtualBox",
        _ => "unknown hypervisor",
    })
}
