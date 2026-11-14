-- RUN: %dhall --check %lang/tests/type-inference/success/unit/LetNestedTypeSynonymA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
