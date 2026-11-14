-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListNormalizeTypeAnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[\] : List Bool}}
