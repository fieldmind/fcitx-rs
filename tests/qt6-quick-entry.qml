import QtQuick

Rectangle {
    width: 400
    height: 120
    color: "white"

    TextInput {
        objectName: "entry"
        x: 40
        y: 45
        width: 320
        height: 30
        focus: true
        font.pixelSize: 22
    }
}
