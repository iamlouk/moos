-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeParenAnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(merge x y : t\)}}
