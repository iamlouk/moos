-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/filter/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Natural}}
