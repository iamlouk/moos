-- RUN: %dhall --check %lang/tests/type-inference/success/unit/LetTypeSynonymA.dhall | FileCheck %s

-- CHECK: {{Bool}}
