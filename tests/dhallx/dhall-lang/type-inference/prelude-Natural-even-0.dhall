-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/even/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
