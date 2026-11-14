-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/build/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
