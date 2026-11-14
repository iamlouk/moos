-- RUN: %dhall --parse %lang/tests/parser/success/text/templateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\record : [{] name : Text, value : Double, taxed_value : Double, in_ca : Bool [}] -> "Hello \$[{]record\.name[}]}}
-- CHECK-NEXT: {{You have just won \$[{]Double/show record\.value[}] dollars!}}
-- CHECK-NEXT: {{\$[{]if record\.in_ca then "Well, \$[{]Double/show record\.taxed_value[}] dollars, after taxes" else ""[}]}}
-- CHECK-NEXT: {{"}}
