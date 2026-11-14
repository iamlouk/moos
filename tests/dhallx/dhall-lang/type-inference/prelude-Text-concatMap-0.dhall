-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Text/concatMap/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
