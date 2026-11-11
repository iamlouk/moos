-- RUN: not %dhall --normalize < %s 2>&1 | FileCheck %s
-- CHECK: remote imports are not supported
https://example.com/x.dhall
