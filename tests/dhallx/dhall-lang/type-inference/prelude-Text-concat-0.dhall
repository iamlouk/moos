-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Text/concat/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
