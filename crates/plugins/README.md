# Optional plugin layer

Plugins are business features. They receive normalized events and call host services through the
SDK. A plugin must not import an adapter, open an adapter socket, inspect `platform_extension`, or
reimplement delivery retries, media transport, permissions, scheduling, or storage transactions.

The root workspace keeps these packages available for packaging, while the default build only
contains `acumen-host`. Use `scripts/araea check plugin` when a plugin changed.
