-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/odd/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
