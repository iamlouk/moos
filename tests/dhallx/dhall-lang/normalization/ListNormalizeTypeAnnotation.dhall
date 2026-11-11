-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListNormalizeTypeAnnotationA.dhall | FileCheck %s

-- CHECK: {{\[\] : List Bool}}
