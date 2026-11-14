-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/show/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
