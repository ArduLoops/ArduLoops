# Logs

**Controller → Logs** has two views of your DataFlash logs. **Flights** shows how the flights of one board changed over time. **Table** shows every log and the actions on it. The app remembers the view you select.

## Flights

The graph shows the score of the last 5 to 10 flights in three zones: good, fair and poor. Copters and planes have a score, and a rover has none: on a rover this view is called **Drives**. The app shows it as a face, a word and the height of the point, not as a number. The higher the point, the better the flight. The top edge is a flight with no disturbance at all, thus no real vehicle gets there. Use the height only to compare flights of the same vehicle. The graph and the feed mark the best flight of the board. When that flight is older than the flights on the graph, a dashed line shows its level and date.

The score has four parts. Click a part above the graph to see its history:

| Part | What it measures | What it is compared with |
|---|---|---|
| **PID** | the angle error, and the turning that nobody asked for (roll and pitch) | the angle limit, and the rate that the controller can ask for |
| **Filters** | the noise that is left in the motor commands or in the surface commands | the distance from the hover throttle to the end of the range, or the free travel of the surface |
| **Vibration** | accelerometer vibration and clipping | the critical limits of ArduPilot: 60 m/s² and 100 clips |
| **Motors** | how different the motors work, the time that a motor is at its limit | the distance from the hover throttle to the end of the range |
| **Servos** (planes, in place of Motors) | how far a control surface flies off centre, the time that it is at its limit | the full travel |

**One rule gives all the scores.** Each measure is a share of the reserve that the vehicle has. The reserve comes from the parameters and the log of that vehicle, so there are no fixed limits for all vehicles. The score is ζ, the damping ratio of a control loop that overshoots by that share *u*:

ζ = −ln *u* / √(π² + ln² *u*)

| Share of the reserve | Score ζ | Meaning in control theory |
|---|---|---|
| 4.6% | 0.7: good from here | the usual optimum of a control loop: fast, almost no overshoot |
| 25% | 0.4: poor below this | the quarter-amplitude decay (Ziegler and Nichols): the loop swings, but it settles |
| 100% | 0 | no damping |

For vibration, the good zone ends at half of the critical limit (30 m/s², the warning limit of ArduPilot), and the poor zone starts at the critical limit. When you open a flight, each part shows its measurement and the edge of the good zone for that vehicle.

The PID part does not include an error that is new, such as a gust: it includes only the error that the controller had the time to remove. The rule for this is the minimum-variance measure of control performance (Harris, 1989).

**Overall** is the same rule for the RMS of the four shares. Thus, the largest share has the most effect. A crash is always in the poor zone. A hollow point means that the log does not have the data for all four parts. A grey mark on the lower edge is a flight with no score: it was too short, the log has too little data, or the vehicle is not a copter or a plane.

**Loop response** is below the four parts when you open a flight. It tells how each axis follows its command: how fast it answers, and by how much it overshoots. The zones are the same as for the score: up to 4.6% is good, and more than 25.4% is poor. An axis that answers slowly is fair. The data is from PIDReview. Most flights do not have the data for this measurement. It needs sharp, held stick moves or System ID, and a log of 50 Hz or more without breaks. When an axis was not measured, the line shows what was missing.

The response is a property of the tune, and not of one flight. Thus, it is not in the score. When the last measurement of an axis is poor, one line above the graph shows it, with its date. If the PID gains, the filters, or the motor output settings changed after that, the dot is a ring. Click the line to open the flight with the measurement.

When a loop swings, PIDReview calculates new gains. It uses the measured response and the gains in the log, and it shows the overshoot that it calculates for the new gains. One step decreases a gain by 30% at most. The result is a calculation: measure the response again after the change. PIDReview also reports an oscillation when the tracking error has one narrow line in its spectrum. It ignores wide noise and the test signal of System ID.

HardwareReport uses only the time in flight. It does not report what occurs on the ground or after you disarm. Each rule uses a limit from the ArduPilot source when ArduPilot has one, such as the vibration limit, the test ratio of the EKF, or the PWM of full thrust. ArduPilot has no limit for some values, and there we use a common one: a voltage sag of 0.5 V and 1.0 V for each cell, a current of 30C, a hover throttle of 65%, and an HDop of 2.0.

HardwareReport also shows what the autopilot reported itself: failsafes, a loss of thrust, a CPU failsafe, an internal error, and a crash dump. If the vehicle lost its attitude and then flew on, that is a warning, and a fall is a critical issue. The data from after a fall is not used, because it is the result and not the cause. If the vehicle did not arm, you see the last checks that refused it. If the firmware release has a known bug that can act on this vehicle, you see the bug and the release that corrected it.

FilterReview needs gyro batches or raw IMU records from the flight. It calculates the noise and the delay of the filters where they were at each moment, as ArduPilot sets them. It proposes a change only when the change makes the delay less and does not add noise. A log that has only the RATE message gives no result, because that data is from after the filters.

Strong wind can still decrease the score, so compare similar flights. The score does not include the time in AutoTune, flips and System ID. For a plane, it also does not include MANUAL, TRAINING, ACRO and THERMAL. For a QuadPlane, it does not include the time on the lift motors. It is a measurement of the log. It is not a check that the vehicle is safe to fly.

Below the graph, the feed shows the flights, newest first, and the parameters and firmware that changed between them. The hover throttle that the vehicle learns in flight is not in these changes. Click a flight to see its four parts, its loop response, the most important findings, and the questions for the assistant. Click a change to see each parameter. The **⋯** menu is the same as in the table.

A log without a flight is only in the table. Logs that you loaded from files can be from different boards, so the feed does not compare them.

## Table

The table has the logs on the vehicle, the copies on this computer, and the copies in your account's cloud. Each flight is one row. The **Where** marks show where the log is: board (amber), this computer (cyan), cloud (indigo). A lit mark means the log is there.

Each row shows the date, the time the vehicle was armed and the number of flights (**no takeoff** when the motors only ran on the ground), **Flags** (crash check, errors, failsafes, low battery, vibration clipping), **Changes** (parameters and firmware that changed since the previous log from the same board), your note, and the size. Hold the pointer on Flags or Changes to see the details. Armed time, Flags and Changes come from the copy on this computer, so a log that is only on the board shows them after you download it.

**Download** copies a log to this computer. **Download all** puts every log that is not on this computer in a queue; one log downloads at a time. **Show** opens the folder with the file. The [assistant](assistant.md) can measure a saved log: open the row's **⋯** menu and pick **Ask the assistant about this log**. The measurement describes the file. It is not a tuning recipe.

**★** stars a log, and the note cell keeps a short note. Click the note cell to edit it. Stars and notes are kept in the local catalog by the contents of the file, so they stay when the file moves. Starring a log that is only on the board downloads it first.

**This controller** is the board on the link, or the last board seen when there is no link. **All controllers** is every board this app has saved a log for. Search finds a log number, a note, a frame or a firmware. Click a column name to sort.

Messages appear in the bar above the table, on one line. The table does not move.

**Compare with the previous flight** is one of the assistant's questions about a log, and the bar above the table offers it when a new flight is downloaded. The assistant names the parameters that changed between the two flights and what got better, worse, or cannot be compared. A step response needs fast logging and quick stick movements in both flights; when one of them has none, the assistant says so and tells you what to fly next.

## Anonymise

**Anonymise…** writes an anonymised copy of the selected logs as one `.zip` in your Downloads folder. It can move every position so that home is at 0° N 0° E (distances and heights stay), move the date to the first week of 2000, remove the board serial, and clear the status lines. Parameters stay. The original files are not changed.

## Delete and clean up

**Delete…** moves files on this computer to the Recycle Bin. A copy in the cloud is deleted only when you select **From the cloud**. **⋯ → Clean up…** finds logs to delete by age, never armed, armed for a short time, unreadable header, or duplicate. Starred logs are kept unless you include them. The list and the total show before anything is deleted.

**⋯ → Erase board…** clears the logs on the vehicle. It waits until the vehicle says that the erase finished. Your copies and the parameters are not changed. The vehicle must be disarmed.

## Download new logs on connect

**⋯ → Download new logs on connect** is set for each controller. When the board connects, the app downloads the logs that are newer than the last log it saw. This also works when another tab is open.

## Cloud

When you sign in, stars and notes sync to your account. **⋯ → Cloud…** sets which log files upload: **Off**, **Starred only**, or **Every downloaded log**. Uploading is off until you select an option. Files are compressed. The storage of your plan is: free 100 MB, start 500 MB, plus 2 GB. When the storage is full, uploads stop and nothing is deleted.

A log that is only in the cloud shows **Download** on another computer. The assistant can read such a log; it downloads the log the first time a tool reads it. **Remove from the cloud…** deletes the cloud copy for all devices; the copy on this computer stays.

The cloud keeps the original log, with the position, the date and the board serial. Only you can read it. Use **Anonymise…** to give a log to another person.

## Telemetry log

**Options → Telemetry log** records the live MAVLink stream as a Mission Planner `.tlog` while the link is up. You pick the folder. This is a recording of the link. The assistant does not treat it as a DataFlash file.
