import QtQuick

Rectangle {
    width: 440
    height: 150
    color: "white"

    TextInput {
        id: first
        objectName: "first"
        x: 40
        y: 25
        width: 350
        height: 30
        focus: true
        font.pixelSize: 22
        Keys.onTabPressed: (event) => {
            second.forceActiveFocus()
            event.accepted = true
        }
    }
    TextInput {
        id: second
        objectName: "second"
        x: 40
        y: 85
        width: 350
        height: 30
        font.pixelSize: 22
    }
}
