-- RUN: not %dhall --normalize < %s 2>&1 | FileCheck %s
-- a missing `text:` target is an import error (recoverable by `?`)
-- CHECK: No such file
text:./data/nope.txt
