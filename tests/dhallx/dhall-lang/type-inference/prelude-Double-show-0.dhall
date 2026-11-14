-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Double/show/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
