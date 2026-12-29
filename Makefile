.DEFAULT_GOAL := help

ROOT := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))

.PHONY: help check-host check-plugin build-host build-plugin build-fast release

help:
	@printf '%s\n' 'Acumen workspace:' '  make check-host     host boundary + compile check' '  make check-plugin [PLUGIN=name]' '  make build-host' '  make build-plugin [PLUGIN=name]' '  make build-fast     cached incremental release build (all binaries)' '  make release ARGS="--version X --prev Y"'

check-host:
	@$(ROOT)/scripts/araea check host

check-plugin:
	@$(ROOT)/scripts/araea check plugin $(PLUGIN)

build-host:
	@$(ROOT)/scripts/araea build host

build-plugin:
	@$(ROOT)/scripts/araea build plugin $(PLUGIN)

build-fast:
	@$(ROOT)/scripts/araea build fast --all $(ARGS)

release:
	@$(ROOT)/scripts/araea release $(ARGS)
