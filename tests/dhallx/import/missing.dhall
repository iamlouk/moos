-- RUN: not %dhall --normalize < %s 2>&1 | FileCheck %s
-- CHECK: `missing` import has no value
missing
