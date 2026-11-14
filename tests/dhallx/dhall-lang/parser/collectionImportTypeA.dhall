-- RUN: %dhall --parse %lang/tests/parser/success/collectionImportTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] example0 = None \./type\.dhall, example1 = \[\] : List List \./type\.dhall [}]}}
