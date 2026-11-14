-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/even/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
