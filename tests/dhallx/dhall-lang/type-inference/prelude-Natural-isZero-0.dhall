-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/isZero/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
