-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Text/concatMapSep/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
