-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Text/concatMapSep/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
