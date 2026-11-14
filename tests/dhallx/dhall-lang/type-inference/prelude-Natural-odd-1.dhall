-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/odd/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
