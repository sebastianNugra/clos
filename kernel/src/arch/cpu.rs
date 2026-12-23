//! CPU identification and protection features.

use core::arch::x86_64::{__cpuid, __cpuid_count};

use x86_64::registers::control::{Cr0, Cr0Flags, Cr4, Cr4Flags};
use x86_64::registers::model_specific::{Efer, EferFlags, Msr};

/// Sets up what programs can and cannot do with the CPU, besides memory.
///
/// Returns the names of the protections that not every CPU has, and whether they
/// are on now. They are a second line of defense: programs are isolated without
/// them too.
///
/// # Safety
///
/// Must run on the boot CPU while no page of the kernel is accessible to
/// programs.
pub unsafe fn protect() -> [(&'static str, bool); 3] {
    const IA32_SYSENTER_CS: u32 = 0x174;
    let (ebx, ecx) = if __cpuid(0).eax >= 7 {
        let features = __cpuid_count(7, 0);
        (features.ebx, features.ecx)
    } else {
        (0, 0)
    };
    // The kernel cannot run or use the memory of programs by mistake, and
    // programs cannot ask where the descriptor tables are.
    let smep = ebx & 1 << 7 != 0;
    let smap = ebx & 1 << 20 != 0;
    let umip = ecx & 1 << 2 != 0;
    // SAFETY: the kernel is compiled without floating point and vector
    // instructions and does not use the memory of programs through their
    // addresses, so none of this changes how it runs.
    unsafe {
        Cr0::update(|flags| {
            // Read-only pages are read-only for the kernel too.
            flags.insert(Cr0Flags::WRITE_PROTECT);
            // CLOS does not save the state of the floating point unit, so
            // programs cannot have one. Otherwise they could see each other's.
            flags.insert(Cr0Flags::EMULATE_COPROCESSOR);
            flags.remove(Cr0Flags::MONITOR_COPROCESSOR | Cr0Flags::TASK_SWITCHED);
        });
        Cr4::update(|flags| {
            flags.remove(Cr4Flags::OSFXSR | Cr4Flags::OSXSAVE | Cr4Flags::FSGSBASE);
            flags.set(Cr4Flags::SUPERVISOR_MODE_EXECUTION_PROTECTION, smep);
            flags.set(Cr4Flags::SUPERVISOR_MODE_ACCESS_PREVENTION, smap);
            flags.set(Cr4Flags::USER_MODE_INSTRUCTION_PREVENTION, umip);
        });
        // System calls enter through an interrupt gate only.
        Efer::update(|flags| flags.remove(EferFlags::SYSTEM_CALL_EXTENSIONS));
        Msr::new(IA32_SYSENTER_CS).write(0);
    }
    [("SMEP", smep), ("SMAP", smap), ("UMIP", umip)]
}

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
        for (leaf, chunk) in (0x8000_0002u32..).zip(bytes.as_chunks_mut::<16>().0) {
            let result = __cpuid(leaf);
            let registers = [result.eax, result.ebx, result.ecx, result.edx];
            for (register, target) in registers.iter().zip(chunk.as_chunks_mut::<4>().0) {
                target.copy_from_slice(&register.to_le_bytes());
            }
        }
    }
    Brand { bytes }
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

/// Fills a buffer from the random number generator of the CPU, if it has one
/// that works.
pub fn read_random(buffer: &mut [u8]) -> bool {
    if __cpuid(1).ecx & (1 << 30) == 0 {
        return false;
    }
    buffer.chunks_mut(8).all(|part| {
        // The generator can be busy for a moment. The manual asks for ten tries.
        let value = (0..10).find_map(|_| {
            let (value, valid): (u64, u8);
            // SAFETY: the CPU has this instruction, and it only writes to
            // registers and flags.
            unsafe {
                core::arch::asm!(
                    "rdrand {value}",
                    "setc {valid}",
                    value = out(reg) value,
                    valid = out(reg_byte) valid,
                    options(nomem, nostack),
                );
            }
            (valid == 1).then_some(value)
        });
        value.is_some_and(|value| {
            part.copy_from_slice(&value.to_le_bytes()[..part.len()]);
            true
        })
    })
}
