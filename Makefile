.DEFAULT_GOAL := help

ROOT := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))

.PHONY: help check-host check-contract check-plugin test-smoke test-e2e perf-baseline perf-live build-host build-plugin build-fast release

help:
	@printf '%s\n' 'Acumen workspace:' '  make check-host     host boundary + compile check' '  make check-contract contract copies + fixtures' '  make check-plugin [PLUGIN=name]' '  make test-smoke     contract smoke + core tests' '  make test-e2e       deterministic mock end-to-end' '  make perf-baseline  write docs/performance/baseline-*.json' '  make build-fast     cached incremental release build (all binaries)' '  make release ARGS="--version X --prev Y"'

check-host:
	@$(ROOT)/scripts/araea check host

check-contract:
	@$(ROOT)/scripts/araea check contract

check-plugin:
	@$(ROOT)/scripts/araea check plugin $(PLUGIN)

test-smoke:
	@$(ROOT)/scripts/araea test smoke

test-e2e:
	@$(ROOT)/scripts/araea test e2e

perf-baseline:
	@$(ROOT)/scripts/araea perf baseline $(ARGS)

perf-live:
	@$(ROOT)/scripts/araea perf live

build-host:
	@$(ROOT)/scripts/araea build host

build-plugin:
	@$(ROOT)/scripts/araea build plugin $(PLUGIN)

build-fast:
	@$(ROOT)/scripts/araea build fast --all $(ARGS)

release:
	@$(ROOT)/scripts/araea release $(ARGS)
