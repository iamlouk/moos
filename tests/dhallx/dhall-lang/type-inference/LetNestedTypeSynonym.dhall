-- RUN: %dhall --check %lang/tests/type-inference/success/unit/LetNestedTypeSynonymA.dhall | FileCheck %s

-- CHECK: {{Bool}}
