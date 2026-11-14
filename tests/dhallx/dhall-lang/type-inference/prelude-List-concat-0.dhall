-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/concat/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Natural}}
