-- RUN: not %dhall --normalize < %s 2>&1 | FileCheck %s
-- CHECK: Type error
./data/doesNotTypecheck.dhall
