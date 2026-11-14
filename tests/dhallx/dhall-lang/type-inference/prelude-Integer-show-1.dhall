-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Integer/show/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
