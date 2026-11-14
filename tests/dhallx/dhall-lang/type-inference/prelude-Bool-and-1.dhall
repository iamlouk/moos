-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/and/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
