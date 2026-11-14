-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/or/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
