-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/and/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
