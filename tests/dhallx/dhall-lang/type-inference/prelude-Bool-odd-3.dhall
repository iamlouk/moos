-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/odd/3A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
