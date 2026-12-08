var d = new Date(2020, 1, 29, 13, 45, 6, 789);
console.log(d.getFullYear(), d.getMonth(), d.getDate(), d.getDay(), d.getHours(), d.getMinutes(), d.getSeconds(), d.getMilliseconds());
console.log(d.toISOString(), String(d), d.toUTCString(), JSON.stringify({d}));
console.log(Date.parse('2020-02-29T13:45:06.789Z') === d.getTime(), Date.parse('2020-02-30'), Date.UTC(1970, 0, 1), new Date(0).toISOString(), new Date(8.64e15 + 1).getTime());
console.log(Date.parse('Sat, 29 Feb 2020 13:45:06 GMT'), Date.parse(d.toString()) === Math.floor(d.getTime() / 1000) * 1000, new Date('March 7, 2021').getDate());
d.setMonth(11, 31); console.log(d.toISOString(), d.setFullYear(1), d.getFullYear(), new Date(-1).toISOString(), new Date(-62198755200000).toISOString());
console.log(typeof Date(), new Date(NaN).toString(), d - new Date(d.getTime() - 5), d.getTimezoneOffset(), Object.prototype.toString.call(d), `${new Date(0)}`);
