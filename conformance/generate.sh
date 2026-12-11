#!/usr/bin/env sh
# Regenerates conformance/fixtures from laravel-notification-channels/fcm 6.2.0 and the kreait/firebase-php pipeline
# it sends with. Run through `scripts/kit parity regenerate`, which uses the PHP image pinned in parity.toml.
set -eu
cd "$(dirname "$0")/php"
composer install --no-interaction --no-progress --quiet
php generate.php
