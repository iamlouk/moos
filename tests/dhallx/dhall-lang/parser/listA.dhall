-- RUN: %dhall --parse %lang/tests/parser/success/listA.dhall | FileCheck %s

-- CHECK: {{\[\[1, 2, 3\], \(\[1, 2, 3\] : List Integer\), \[\] : List List Integer\]}}
