# CLOS build. Run `make help` for the list of targets.

CARGO ?= $(or $(shell command -v cargo),$(HOME)/.cargo/bin/cargo)
QEMU ?= qemu-system-x86_64
PYTHON ?= python3
OVMF ?= /usr/share/OVMF/OVMF_CODE_4M.fd

# Keyboard layout that CLOS starts with: us or latam.
KEYBOARD ?= latam
# Look that CLOS starts with, as in its commands but separated by commas:
# THEME=clay,light ACCENT=ff8800 WALLPAPER=waves,orange,gray
THEME ?=
ACCENT ?=
WALLPAPER ?=
# Program that opens at the start. Leave it empty for the shell.
START ?= claude
# Files with your keys for AI services. They are passed to the virtual machine
# when it starts and never become part of the ISO.
ANTHROPIC_KEY_FILE ?= $(HOME)/.clos/anthropic.key
OPENAI_KEY_FILE ?= $(HOME)/.clos/openai.key
CMDLINE := $(if $(START),clos.start=$(START)) clos.keyboard=$(KEYBOARD) $(if $(THEME),clos.theme=$(THEME)) \
	$(if $(ACCENT),clos.accent=$(ACCENT)) $(if $(WALLPAPER),clos.wallpaper=$(WALLPAPER))

CARGO_TARGET_DIR ?= $(CURDIR)/target
export CARGO_TARGET_DIR

TARGET := x86_64-unknown-none
KERNEL := $(CARGO_TARGET_DIR)/$(TARGET)/release/clos-kernel
PROGRAMS := build/programs
TEST_PROGRAMS := build/test-programs
TEST_CA := build/test-ca
PROGRAM_NAMES := hello probe claude chatgpt fetch
ISO := build/clos.iso

# Keeps local paths, and the user names in them, out of the binaries. It
# also makes the result independent of where the project is built.
CARGO_HOME ?= $(HOME)/.cargo
REMAP := --config 'target.$(TARGET).rustflags=["--remap-path-prefix=$(CARGO_HOME)=/cargo","--remap-path-prefix=$(CURDIR)=/clos"]'

key_flag = $(if $(wildcard $(2)),-fw_cfg name=opt/org.clos/$(1)$(comma)file=$(2))
comma := ,
QEMU_FLAGS := -machine q35 -m 512M -vga std -serial stdio \
	-nic user,model=virtio-net-pci -device virtio-rng-pci \
	$(call key_flag,anthropic-key,$(ANTHROPIC_KEY_FILE)) \
	$(call key_flag,openai-key,$(OPENAI_KEY_FILE))
UEFI_FLAGS := -drive if=pflash,unit=0,format=raw,readonly=on,file=$(OVMF)

.PHONY: help kernel programs test-programs iso run run-bios test check clean

help:
	@echo "make iso       build $(ISO)"
	@echo "               (KEYBOARD=us or latam, now $(KEYBOARD))"
	@echo "               (THEME=clay,light WALLPAPER=waves,orange,gray ACCENT=ff8800)"
	@echo "               (START=claude, chatgpt or empty, now $(START))"
	@echo "make run       boot the ISO in QEMU with UEFI"
	@echo "make run-bios  boot the ISO in QEMU with BIOS"
	@echo "make test      unit tests, then boot tests in QEMU"
	@echo "make check     formatting and lints"
	@echo "make clean     remove everything that was built"

kernel:
	$(CARGO) build --locked --release --package clos-kernel --target $(TARGET) $(REMAP)

programs:
	$(CARGO) build --locked --profile program --package clos-programs --target $(TARGET) $(REMAP)
	rm -rf $(PROGRAMS)
	mkdir -p $(PROGRAMS)
	cp $(PROGRAM_NAMES:%=$(CARGO_TARGET_DIR)/$(TARGET)/program/%) $(PROGRAMS)

# The same programs, but they also trust the servers of the boot tests.
test-programs:
	sh scripts/make-test-ca.sh $(TEST_CA)
	CLOS_TEST_ROOT=$(CURDIR)/$(TEST_CA)/root.der $(CARGO) build --locked --profile program \
		--package clos-programs --target $(TARGET) --target-dir $(CARGO_TARGET_DIR)/tests $(REMAP)
	rm -rf $(TEST_PROGRAMS)
	mkdir -p $(TEST_PROGRAMS)
	cp $(PROGRAM_NAMES:%=$(CARGO_TARGET_DIR)/tests/$(TARGET)/program/%) $(TEST_PROGRAMS)

build/limine/.version: scripts/fetch-limine.sh
	sh scripts/fetch-limine.sh

build/licenses.txt: Cargo.lock scripts/collect-licenses.py
	$(PYTHON) scripts/collect-licenses.py $(CARGO) $@

iso: kernel programs build/limine/.version build/licenses.txt
	sh scripts/make-iso.sh $(KERNEL) $(PROGRAMS) $(ISO) "$(strip $(CMDLINE))"

run: iso
	$(QEMU) $(QEMU_FLAGS) $(UEFI_FLAGS) -cdrom $(ISO)

run-bios: iso
	$(QEMU) $(QEMU_FLAGS) -cdrom $(ISO)

test: kernel programs test-programs build/limine/.version
	$(CARGO) test --locked --quiet
	$(PYTHON) tests/boot_tests.py $(KERNEL) $(PROGRAMS) $(TEST_PROGRAMS) $(TEST_CA) \
		--screenshots build/screenshots

check:
	$(CARGO) fmt --all --check
	$(CARGO) clippy --locked --all-targets -- --deny warnings
	$(CARGO) clippy --locked --release --package clos-kernel --target $(TARGET) $(REMAP) -- --deny warnings
	$(CARGO) clippy --locked --profile program --package clos-programs --target $(TARGET) $(REMAP) -- --deny warnings

clean:
	$(CARGO) clean
	rm -rf build
