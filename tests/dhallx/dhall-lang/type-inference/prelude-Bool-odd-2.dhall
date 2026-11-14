-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/odd/2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
