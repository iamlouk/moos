-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeParenAnnotationA.dhall | FileCheck %s

-- CHECK: {{\(merge x y : t\)}}
