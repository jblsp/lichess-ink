#!/bin/sh

# NickelMenu starts commands in /, not in the app directory.
case $0 in
    */*) cd "${0%/*}" || exit 1 ;;
esac

# Development builds write bounded, redacted diagnostics beside the binary.
# Never append raw process or helper output, or depend on writable storage.
exec ./kobo >/dev/null 2>&1
