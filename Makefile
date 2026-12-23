# CLOS build. Run `make help` for the list of targets.

CARGO ?= cargo
QEMU ?= qemu-system-x86_64
PYTHON ?= python3
OVMF ?= /usr/share/OVMF/OVMF_CODE_4M.fd

CARGO_TARGET_DIR ?= $(CURDIR)/target
export CARGO_TARGET_DIR

TARGET := x86_64-unknown-none
KERNEL := $(CARGO_TARGET_DIR)/$(TARGET)/release/clos-kernel
ISO := build/clos.iso

QEMU_FLAGS := -machine q35 -m 512M -vga std -serial stdio
UEFI_FLAGS := -drive if=pflash,unit=0,format=raw,readonly=on,file=$(OVMF)

.PHONY: help kernel iso run run-bios test check clean

help:
	@echo "make iso       build $(ISO)"
	@echo "make run       boot the ISO in QEMU with UEFI"
	@echo "make run-bios  boot the ISO in QEMU with BIOS"
	@echo "make test      unit tests, then boot tests in QEMU"
	@echo "make check     formatting and lints"
	@echo "make clean     remove everything that was built"

kernel:
	$(CARGO) build --locked --release --package clos-kernel --target $(TARGET)

build/limine/.version: scripts/fetch-limine.sh
	sh scripts/fetch-limine.sh

iso: kernel build/limine/.version
	sh scripts/make-iso.sh $(KERNEL) $(ISO)

run: iso
	$(QEMU) $(QEMU_FLAGS) $(UEFI_FLAGS) -cdrom $(ISO)

run-bios: iso
	$(QEMU) $(QEMU_FLAGS) -cdrom $(ISO)

clean:
	$(CARGO) clean
	rm -rf build
